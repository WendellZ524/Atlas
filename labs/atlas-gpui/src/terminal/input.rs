//! Windows sends printable text through WM_CHAR or an IME result. Only consume
//! key-downs which have their own terminal meaning, so translation can still run.
use super::Dock;
use gpui::{
    Bounds, Context, EntityInputHandler, KeyDownEvent, Pixels, Point, UTF16Selection, Window,
};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    Input(String),
    Copy,
    Paste,
    Toggle,
    Scroll(i32),
}

pub(super) fn key(event: &KeyDownEvent, app_cursor: bool) -> Option<Command> {
    let stroke = &event.keystroke;
    let name = stroke.key.as_str();
    let m = stroke.modifiers;
    if event.prefer_character_input || m.platform {
        return None;
    }

    // AltGr and dead keys must reach Windows. Leave system hotkeys intact too.
    if !m.alt {
        let shortcut = match (m.control, m.shift, name) {
            (true, false, "\x60" | "backquote") => Some(Command::Toggle),
            (true, true, "c") | (true, false, "insert") => Some(Command::Copy),
            (true, _, "v") | (false, true, "insert") => Some(Command::Paste),
            (false, true, "pageup") => return Some(Command::Scroll(1)),
            (false, true, "pagedown") => return Some(Command::Scroll(-1)),
            _ => None,
        };
        if shortcut.is_some() {
            return shortcut.filter(|_| !event.is_held);
        }
    } else if matches!(name, "f4" | "tab" | "space" | "escape") {
        return None;
    }

    // xterm encodes Shift, Alt and Ctrl as a one-based bit mask.
    let modifier = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let cursor = |suffix: char, application: bool| match modifier {
        1 if application => format!("\x1bO{suffix}"),
        1 => format!("\x1b[{suffix}"),
        _ => format!("\x1b[1;{modifier}{suffix}"),
    };
    let numbered = |number: u8| match modifier {
        1 => format!("\x1b[{number}~"),
        _ => format!("\x1b[{number};{modifier}~"),
    };
    let sequence = match name {
        "up" => cursor('A', app_cursor),
        "down" => cursor('B', app_cursor),
        "right" => cursor('C', app_cursor),
        "left" => cursor('D', app_cursor),
        "home" => cursor('H', app_cursor),
        "end" => cursor('F', app_cursor),
        "insert" => numbered(2),
        "delete" => numbered(3),
        "pageup" => numbered(5),
        "pagedown" => numbered(6),
        "f1" => cursor('P', true),
        "f2" => cursor('Q', true),
        "f3" => cursor('R', true),
        "f4" => cursor('S', true),
        "f5" => numbered(15),
        "f6" => numbered(17),
        "f7" => numbered(18),
        "f8" => numbered(19),
        "f9" => numbered(20),
        "f10" => numbered(21),
        "f11" => numbered(23),
        "f12" => numbered(24),
        "tab" if m.shift => "\x1b[Z".into(),
        _ => {
            let ch = match name {
                "enter" => '\r',
                "escape" => '\x1b',
                "tab" => '\t',
                "backspace" if m.control => '\x17',
                "backspace" => '\x7f',
                _ if m.control => control_code(name)?,
                _ if m.alt && name.len() == 1 => {
                    let key = name.chars().next()?;
                    stroke
                        .key_char
                        .as_deref()
                        .and_then(|s| s.chars().next())
                        .unwrap_or_else(|| {
                            if m.shift {
                                key.to_ascii_uppercase()
                            } else {
                                key
                            }
                        })
                }
                _ => return None,
            };
            if m.alt {
                format!("\x1b{ch}")
            } else {
                ch.to_string()
            }
        }
    };
    Some(Command::Input(sequence))
}

fn control_code(name: &str) -> Option<char> {
    match name {
        "space" | "@" | "2" => Some('\0'),
        "[" | "3" => Some('\x1b'),
        "\\" | "4" => Some('\x1c'),
        "]" | "5" => Some('\x1d'),
        "^" | "6" => Some('\x1e'),
        "_" | "/" | "7" => Some('\x1f'),
        "?" | "8" => Some('\x7f'),
        _ => match name.as_bytes() {
            [letter @ b'a'..=b'z'] => Some((letter - b'a' + 1) as char),
            _ => None,
        },
    }
}

// The editable document exposed to Windows consists only of uncommitted text.
// The terminal and its selection are owned by the shell and grid respectively.
#[derive(Default)]
pub(super) struct Composition {
    text: String,
    selection: Range<usize>,
    layout: Option<(gpui::ShapedLine, Point<Pixels>)>,
}

impl Composition {
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn is_composing(&self) -> bool {
        !self.text.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.text.clear();
        self.selection = 0..0;
        self.layout = None;
    }

    pub(super) fn set_layout(&mut self, line: gpui::ShapedLine, origin: Point<Pixels>) -> Pixels {
        // The IME can move the caret within an uncommitted syllable.
        let end = self.selection.end;
        let offset = self.span(end..end).0.start;
        let x = origin.x + line.x_for_index(offset);
        self.layout = Some((line, origin));
        x
    }

    fn bounds(&self, range: Range<usize>, caret: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some((line, origin)) = &self.layout else {
            return caret;
        };
        let span = self.span(range).0;
        let start = line.x_for_index(span.start);
        let width = (line.x_for_index(span.end) - start).max(gpui::px(1.));
        Bounds::new(
            gpui::point(origin.x + start, origin.y),
            gpui::size(width, caret.size.height),
        )
    }

    fn len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    // GPUI offsets are UTF-16 code units. Round a split surrogate forward.
    fn span(&self, range: Range<usize>) -> (Range<usize>, Range<usize>) {
        let offset = |requested: usize| {
            let mut units = 0;
            for (index, ch) in self.text.char_indices() {
                if units >= requested {
                    return (index, units);
                }
                units += ch.len_utf16();
            }
            (self.text.len(), units)
        };
        let (a, start) = offset(range.start);
        let (b, end) = offset(range.end.max(range.start));
        (a..b, start..end)
    }

    fn mark(&mut self, text: &str, selection: Option<Range<usize>>) {
        self.clear();
        self.text.push_str(text);
        let end = self.len();
        self.selection = selection
            .map(|range| self.span(range).1)
            .unwrap_or(end..end);
    }
}

impl EntityInputHandler for Dock {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (bytes, units) = self.input.span(range);
        *adjusted = Some(units);
        Some(self.input.text()[bytes].to_owned())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.input.len())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.input.selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.input.is_composing().then(|| 0..self.input.len())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.clear();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Windows sends GCS_RESULTSTR once. An empty result cancels composition.
        self.input.clear();
        if !text.is_empty() && self.focus.is_focused(window) {
            self.send(text);
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GCS_COMPSTR always replaces the entire preedit, never the shell line.
        if self.focus.is_focused(window) {
            self.input.mark(text, selection);
        } else {
            self.input.clear();
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.input.bounds(range, self.caret))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Keystroke;

    fn event(name: &'static str) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(name).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn terminal_interrupt_and_clipboard_commands_are_distinct() {
        assert_eq!(
            key(&event("ctrl-c"), false),
            Some(Command::Input("\x03".into()))
        );
        assert_eq!(key(&event("ctrl-shift-c"), false), Some(Command::Copy));
        assert_eq!(key(&event("ctrl-v"), false), Some(Command::Paste));
        assert_eq!(key(&event("ctrl-shift-v"), false), Some(Command::Paste));
        assert_eq!(key(&event("ctrl-\x60"), false), Some(Command::Toggle));
        let mut held = event("ctrl-v");
        held.is_held = true;
        assert_eq!(key(&held, false), None);
    }

    #[test]
    fn ordinary_characters_and_altgr_reach_windows_translation() {
        for name in ["f", "shift-f", "space", "win-e", "alt-f4"] {
            assert_eq!(key(&event(name), false), None);
        }
        let mut altgr = event("ctrl-alt-q");
        altgr.prefer_character_input = true;
        altgr.keystroke.key_char = Some("@".into());
        assert_eq!(key(&altgr, false), None);
    }

    #[test]
    fn editing_and_navigation_use_terminal_sequences() {
        for (name, app_cursor, expected) in [
            ("enter", false, "\r"),
            ("backspace", false, "\x7f"),
            ("delete", false, "\x1b[3~"),
            ("left", false, "\x1b[D"),
            ("left", true, "\x1bOD"),
            ("ctrl-right", true, "\x1b[1;5C"),
            ("shift-tab", false, "\x1b[Z"),
            ("ctrl-f", false, "\x06"),
            ("alt-b", false, "\x1bb"),
            ("f5", false, "\x1b[15~"),
        ] {
            assert_eq!(
                key(&event(name), app_cursor),
                Some(Command::Input(expected.into())),
                "{name}"
            );
        }
        assert_eq!(key(&event("shift-pageup"), false), Some(Command::Scroll(1)));
        assert_eq!(
            key(&event("shift-pagedown"), false),
            Some(Command::Scroll(-1))
        );
    }

    #[test]
    fn composition_handles_surrogates_replacement_and_cancellation() {
        let mut input = Composition::default();
        input.mark("zh", None);
        assert!(input.is_composing());
        input.mark("中📁文", Some(2..2));
        assert_eq!(input.selection, 3..3);
        let (span, units) = input.span(1..usize::MAX);
        assert_eq!(&input.text()[span], "📁文");
        assert_eq!(units, 1..4);
        input.mark("", None);
        assert!(!input.is_composing());
        assert_eq!(input.selection, 0..0);
    }
}
