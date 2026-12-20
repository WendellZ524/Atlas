//! Single-line filter and file editors. Only committed text reaches the browser.
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    ShapedLine, SharedString, TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub struct Changed;

pub struct Filter {
    focus: FocusHandle,
    edit: Edit,
    editor_hint: Option<&'static str>,
    layout: Option<(ShapedLine, Point<Pixels>)>,
    scroll: Pixels,
}

impl EventEmitter<Changed> for Filter {}

impl Focusable for Filter {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// GPUI's native input protocol uses UTF-16 code units. The editor and shaped line use UTF-8 bytes.
fn bytes(text: &str, range: Range<usize>) -> Range<usize> {
    let offset = |units: usize| {
        let mut count = 0;
        for (index, ch) in text.char_indices() {
            if count >= units {
                return index;
            }
            count += ch.len_utf16();
        }
        text.len()
    };
    offset(range.start)..offset(range.end.max(range.start))
}

fn utf16(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].encode_utf16().count();
    start..start + text[range].encode_utf16().count()
}

#[derive(Default)]
struct Edit {
    display: String,
    committed: String,
    marked: Option<Range<usize>>,
    before_composition: (usize, usize),
    anchor: usize,
    caret: usize,
}

impl Edit {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, index: usize, extend: bool) {
        self.caret = index;
        if !extend {
            self.anchor = index;
        }
    }

    fn adjacent(&self, right: bool) -> usize {
        if right {
            self.display[self.caret..]
                .graphemes(true)
                .next()
                .map_or(self.caret, |ch| self.caret + ch.len())
        } else {
            self.display[..self.caret]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        }
    }

    fn cancel_composition(&mut self) -> bool {
        if self.marked.take().is_none() {
            return false;
        }
        self.display.clone_from(&self.committed);
        (self.anchor, self.caret) = self.before_composition;
        true
    }

    fn replace(
        &mut self,
        native_range: Option<Range<usize>>,
        text: &str,
        composing: bool,
        native_selection: Option<Range<usize>>,
    ) {
        // An empty Windows composition cancels preedit. Restore any selection it displaced.
        if text.is_empty() && (composing || (native_range.is_none() && self.marked.is_some())) {
            self.cancel_composition();
            return;
        }
        if composing && self.marked.is_none() {
            self.before_composition = (self.anchor, self.caret);
        }
        let range = native_range
            .map(|r| bytes(&self.display, r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let input = text.replace(['\r', '\n', '\t'], " ");
        let start = range.start;
        self.display.replace_range(range, &input);
        self.marked = composing.then_some(start..start + input.len());
        // Windows gives the selection relative to the newly composed text.
        let selection = native_selection
            .map(|r| bytes(&input, r))
            .unwrap_or(input.len()..input.len());
        self.anchor = start + selection.start;
        self.caret = start + selection.end;
    }

    fn commit_if_ready(&mut self) -> bool {
        if self.marked.is_some() || self.display == self.committed {
            return false;
        }
        self.committed.clone_from(&self.display);
        true
    }
}

impl Filter {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, window, |this, window, cx| {
            if this.edit.cancel_composition() {
                this.layout = None;
                crate::cancel_composition(window);
                cx.notify();
            }
        })
        .detach();
        Self {
            focus,
            edit: Edit::default(),
            editor_hint: None,
            layout: None,
            scroll: px(0.),
        }
    }

    pub fn for_editor(
        initial: &str,
        placeholder: &'static str,
        selection_end: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut f = Self::new(window, cx);
        f.editor_hint = Some(placeholder);
        f.edit.display = initial.to_owned();
        f.edit.committed = initial.to_owned();
        f.edit.caret = selection_end;
        f
    }

    pub fn text(&self) -> &str {
        &self.edit.committed
    }

    pub fn is_composing(&self) -> bool {
        self.edit.marked.is_some()
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.edit.display.clear();
        self.edit.marked = None;
        self.edit.move_to(0, false);
        self.scroll = px(0.);
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.layout = None;
        if self.edit.commit_if_ready() {
            cx.emit(Changed);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        if self.is_composing() || mods.alt || mods.platform || event.prefer_character_input {
            return;
        }
        let edit = &mut self.edit;
        let selected = edit.selection();
        match (mods.control, key.key.as_str()) {
            (true, "a") => {
                edit.anchor = 0;
                edit.caret = edit.display.len();
            }
            (true, "c" | "x") => {
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        edit.display[selected].to_owned(),
                    ));
                    if key.key == "x" {
                        self.replace_text_in_range(None, "", window, cx);
                    }
                }
            }
            (true, "v") => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste(item, window, cx);
                }
            }
            (false, "home") => edit.move_to(0, mods.shift),
            (false, "end") => edit.move_to(edit.display.len(), mods.shift),
            (false, "left" | "right") => {
                let right = key.key == "right";
                let target = if selected.is_empty() || mods.shift {
                    edit.adjacent(right)
                } else if right {
                    selected.end
                } else {
                    selected.start
                };
                edit.move_to(target, mods.shift);
            }
            (false, "backspace" | "delete") => {
                if selected.is_empty() {
                    edit.move_to(edit.adjacent(key.key == "delete"), true);
                }
                self.replace_text_in_range(None, "", window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn hit(&self, x: Pixels) -> Option<usize> {
        let (line, origin) = self.layout.as_ref()?;
        Some(
            line.closest_index_for_x(x - origin.x)
                .min(self.edit.display.len()),
        )
    }

    fn click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if !self.is_composing()
            && let Some(index) = self.hit(event.position.x)
        {
            self.edit.move_to(index, event.modifiers.shift);
            window.notify_text_selection_changed(&self.focus);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let focused = self.focus.is_focused(window);
        let empty = self.edit.display.is_empty();
        let value: SharedString = if empty {
            self.editor_hint.unwrap_or("筛选当前目录").into()
        } else {
            self.edit.display.clone().into()
        };
        let run = TextRun {
            len: value.len(),
            font: window.text_style().font(),
            color: rgb(if empty { 0x75898c } else { 0x193938 }).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(value, px(13.), &[run], None);
        let caret = line.x_for_index(self.edit.caret);
        let available = bounds.size.width - px(2.);
        self.scroll = self
            .scroll
            .min(caret)
            .min(line.width - available)
            .max(caret - available)
            .max(px(0.));
        let origin = point(bounds.left() - self.scroll, bounds.top());
        let x = |index| origin.x + line.x_for_index(index);
        let selected = self.edit.selection();
        let height = bounds.size.height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if focused && !selected.is_empty() {
                window.paint_quad(fill(
                    Bounds::new(
                        point(x(selected.start), origin.y),
                        size(x(selected.end) - x(selected.start), height),
                    ),
                    rgb(0xbce7de),
                ));
            }
            let _ = line.paint(origin, height, TextAlign::Left, None, window, cx);
            if let Some(mark) = &self.edit.marked {
                window.paint_quad(fill(
                    Bounds::new(
                        point(x(mark.start), bounds.bottom() - px(1.)),
                        size(x(mark.end) - x(mark.start), px(1.)),
                    ),
                    rgb(0x008577),
                ));
            }
            if focused && selected.is_empty() {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + caret, origin.y + px(1.)),
                        size(px(1.5), height - px(2.)),
                    ),
                    rgb(0x00796e),
                ));
            }
        });
        if focused
            && self.is_composing()
            && self
                .layout
                .as_ref()
                .is_none_or(|(_, prior)| *prior != origin)
        {
            window.invalidate_character_coordinates();
        }
        self.layout = Some((line, origin));
    }
}

impl Render for Filter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focused = self.focus.is_focused(window);
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_none()
            .items_center()
            .when(self.editor_hint.is_some(), |s| s.w_full())
            .when(self.editor_hint.is_none(), |s| {
                s.w(px(280.)).max_w(gpui::relative(0.38))
            })
            .h(px(34.))
            .px(px(11.))
            .bg(rgb(0xffffff))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(if focused { 0x008577 } else { 0xcfdedc }))
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::click))
            .on_key_down(cx.listener(Self::key_down))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let focus = entity.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        entity.update(cx, |filter, cx| filter.paint(bounds, window, cx));
                    },
                )
                .w_full()
                .h(px(20.)),
            )
    }
}

impl EntityInputHandler for Filter {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.edit.display;
        let span = bytes(text, range);
        *adjusted = Some(utf16(text, span.clone()));
        Some(text[span].to_owned())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.edit.display.encode_utf16().count())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf16(&self.edit.display, self.edit.selection()),
            reversed: self.edit.anchor > self.edit.caret,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let span = bytes(&self.edit.display, range);
        self.edit.anchor = span.start;
        self.edit.caret = span.end;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edit
            .marked
            .clone()
            .map(|r| utf16(&self.edit.display, r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit.marked = None;
        window.notify_text_input_changed(&self.focus);
        self.changed(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        self.edit.replace(range, text, false, None);
        window.notify_text_input_changed(&self.focus);
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        self.edit.replace(range, text, true, selection);
        window.notify_text_input_changed(&self.focus);
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, origin) = self.layout.as_ref()?;
        let span = bytes(&self.edit.display, range);
        let x = origin.x + line.x_for_index(span.start);
        let width = origin.x + line.x_for_index(span.end) - x;
        Some(Bounds::new(
            point(x, origin.y),
            size(width.max(px(1.)), bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.hit(pos.x)?;
        Some(self.edit.display[..index].encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_confirmed_ime_text_changes_the_query() {
        let mut edit = Edit::default();
        edit.replace(None, "📁.jpg", false, None);
        assert!(edit.commit_if_ready());
        edit.replace(Some(2..2), "pin", true, Some(3..3));
        assert!(!edit.commit_if_ready());
        edit.replace(None, "拼yin", true, Some(2..2));
        assert_eq!(edit.caret, "📁拼y".len());
        assert!(!edit.commit_if_ready());
        assert_eq!(edit.committed, "📁.jpg");
        edit.replace(None, "拼音", false, None);
        assert!(edit.commit_if_ready());
        assert_eq!(edit.committed, "📁拼音.jpg");
        assert_eq!(utf16(&edit.display, edit.selection()), 4..4);
        assert!(!edit.commit_if_ready());
    }

    #[test]
    fn cancelled_composition_preserves_the_original_selection_and_query() {
        let mut edit = Edit::default();
        edit.replace(None, "文档", false, None);
        assert!(edit.commit_if_ready());
        edit.move_to(0, true);
        edit.replace(None, "zh", true, None);
        edit.replace(None, "", true, None);
        assert!(!edit.commit_if_ready());
        assert_eq!(edit.display, "文档");
        assert_eq!((edit.anchor, edit.caret), ("文档".len(), 0));
        assert!(edit.marked.is_none());
    }

    #[test]
    fn focus_loss_discards_incomplete_pinyin_but_preserves_committed_query() {
        let mut edit = Edit::default();
        edit.replace(None, "你好.txt", false, None);
        assert!(edit.commit_if_ready());
        edit.anchor = 6;
        edit.caret = 10;
        edit.replace(None, "ni'hao", true, None);
        assert!(edit.cancel_composition());
        assert!(!edit.commit_if_ready());
        assert_eq!(edit.display, "你好.txt");
        assert_eq!(edit.selection(), 6..10);
        assert!(!edit.cancel_composition());
    }

    #[test]
    fn navigation_and_deletion_follow_graphemes() {
        let mut edit = Edit::default();
        edit.replace(None, "中👨‍👦e\u{301}", false, None);
        edit.move_to(edit.adjacent(false), true);
        edit.replace(None, "", false, None);
        assert_eq!(edit.display, "中👨‍👦");
        edit.move_to(edit.adjacent(false), false);
        assert_eq!(edit.caret, "中".len());
        edit.move_to(edit.adjacent(true), true);
        edit.replace(None, "", false, None);
        assert_eq!(edit.display, "中");
    }

    #[test]
    fn native_ranges_never_split_a_surrogate_or_run_past_the_end() {
        let text = "中📁文";
        let span = bytes(text, 2..usize::MAX);
        assert_eq!(&text[span.clone()], "文");
        assert_eq!(utf16(text, span), 3..4);
    }
}
