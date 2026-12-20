//! Stream the visible Alacritty grid into fixed-width GPUI text runs.
use alacritty_terminal::{
    Term,
    event::EventListener,
    term::{
        RenderableContent,
        cell::{Cell, Flags},
        color::Colors,
        point_to_viewport,
    },
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Pixels, TextAlign, TextRun, UnderlineStyle, Window,
    fill, font, outline, point, px, rgb, size,
};

pub(super) const CELL_WIDTH: f32 = 8.;
pub(super) const CELL_HEIGHT: f32 = 19.;
const FONT_SIZE: f32 = 15.;
const BACKGROUND: u32 = 0x111827;
const FOREGROUND: u32 = 0xe6edf6;
const ANSI: [u32; 16] = [
    0x152032, 0xf9818c, 0x65deb2, 0xeaca80, 0x77afff, 0xc59afa, 0x6bd5e5, 0xd2dce8, 0x72859e,
    0xffa7af, 0x99f5ca, 0xffe2a3, 0xa8caff, 0xe1c5ff, 0x9aedf6, 0xffffff,
];

fn dim(rgb: u32) -> u32 {
    u32::from_be_bytes(rgb.to_be_bytes().map(|v| (u16::from(v) * 2 / 3) as u8))
}

pub(super) fn palette(index: usize) -> u32 {
    match index {
        0..=15 => ANSI[index],
        16..=231 => {
            const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let i = index - 16;
            u32::from_be_bytes([0, CUBE[i / 36], CUBE[i / 6 % 6], CUBE[i % 6]])
        }
        232..=255 => (8 + 10 * (index - 232) as u32) * 0x010101,
        257 => BACKGROUND,
        258 => 0x8af1d6,
        259..=266 => dim(ANSI[index - 259]),
        267 => 0xffffff,
        268 => dim(FOREGROUND),
        _ => FOREGROUND,
    }
}

fn resolve(colors: &Colors, color: Color) -> u32 {
    let index = match color {
        Color::Named(name) => name as usize,
        Color::Indexed(index) => usize::from(index),
        Color::Spec(Rgb { r, g, b }) => return u32::from_be_bytes([0, r, g, b]),
    };
    colors[index].map_or_else(
        || palette(index),
        |c| u32::from_be_bytes([0, c.r, c.g, c.b]),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    fg: u32,
    bg: u32,
    flags: Flags,
    underline: Option<u32>,
}

impl Style {
    fn new(cell: &Cell, colors: &Colors, selected: bool, block: Option<u32>) -> Self {
        let mut fg = resolve(colors, cell.fg);
        let mut bg = resolve(colors, cell.bg);
        if cell.flags.contains(Flags::DIM) {
            fg = dim(fg);
        }
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if selected {
            (fg, bg) = (0xffffff, 0x215b71);
        }
        if let Some(cursor) = block {
            (fg, bg) = (if bg == cursor { fg } else { bg }, cursor);
        }
        let flags = cell.flags
            & (Flags::BOLD_ITALIC | Flags::STRIKEOUT | Flags::ALL_UNDERLINES | Flags::WIDE_CHAR);
        Self {
            fg,
            bg,
            flags,
            underline: cell.underline_color().map(|c| resolve(colors, c)),
        }
    }

    fn columns(self) -> usize {
        if self.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        }
    }

    fn plain_background(self) -> bool {
        self.bg == BACKGROUND
            && !self
                .flags
                .intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
    }
}

fn rect(bounds: Bounds<Pixels>, row: usize, column: usize, width: usize) -> Bounds<Pixels> {
    Bounds::new(
        point(
            bounds.left() + px(CELL_WIDTH * column as f32),
            bounds.top() + px(CELL_HEIGHT * row as f32),
        ),
        size(px(CELL_WIDTH * width as f32), px(CELL_HEIGHT)),
    )
}

struct Span {
    row: usize,
    start: usize,
    end: usize,
    style: Style,
    text: String,
}

impl Span {
    fn paint(self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = rect(bounds, self.row, self.start, self.end - self.start);
        let style = self.style;
        if style.bg != BACKGROUND {
            window.paint_quad(fill(area, rgb(style.bg)));
        }
        if !self.text.trim_ascii().is_empty() {
            let mut face = font("Consolas");
            if style.flags.contains(Flags::BOLD) {
                face = face.bold();
            }
            if style.flags.contains(Flags::ITALIC) {
                face = face.italic();
            }
            let run = TextRun {
                len: self.text.len(),
                color: rgb(style.fg).into(),
                font: face,
                ..Default::default()
            };
            let width = px(CELL_WIDTH * style.columns() as f32);
            let line = window.text_system().shape_line(
                self.text.into(),
                px(FONT_SIZE),
                &[run],
                Some(width),
            );
            let _ = line.paint(
                area.origin,
                area.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        if style.flags.contains(Flags::STRIKEOUT) {
            let strike = Bounds::new(
                point(area.left(), area.top() + px(10.)),
                size(area.size.width, px(1.)),
            );
            window.paint_quad(fill(strike, rgb(style.fg)));
        }
        if style.flags.intersects(Flags::ALL_UNDERLINES) {
            let line = UnderlineStyle {
                thickness: px(1.),
                color: Some(rgb(style.underline.unwrap_or(style.fg)).into()),
                wavy: style.flags.contains(Flags::UNDERCURL),
            };
            let origin = point(
                area.left(),
                area.bottom() - px(if line.wavy { 3. } else { 2. }),
            );
            window.paint_underline(origin, area.size.width, &line);
            if style.flags.contains(Flags::DOUBLE_UNDERLINE) {
                window.paint_underline(point(origin.x, origin.y - px(2.)), area.size.width, &line);
            }
        }
    }
}

// Keep runs in grid coordinates. UTF-8 bytes, glyph counts and terminal columns
// differ for wide cells and combining marks. Do not allocate for blank rows.
fn spans(
    content: RenderableContent<'_>,
    shape: CursorShape,
    bounds: Bounds<Pixels>,
    mut draw: impl FnMut(Span),
) -> Option<Bounds<Pixels>> {
    let cursor_color = resolve(content.colors, Color::Named(NamedColor::Cursor));
    let mut caret = None;
    let mut pending: Option<Span> = None;
    for indexed in content.display_iter {
        let cell = indexed.cell;
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let Some(point) = point_to_viewport(content.display_offset, indexed.point) else {
            continue;
        };
        let row = point.line;
        let col = point.column.0;
        let at_cursor = indexed.point == content.cursor.point;
        let selected = content
            .selection
            .is_some_and(|s| s.contains_cell(&indexed, content.cursor.point, shape));
        let block = (at_cursor && shape == CursorShape::Block).then_some(cursor_color);
        let style = Style::new(cell, content.colors, selected, block);
        if at_cursor {
            caret = Some(rect(bounds, row, col, style.columns()));
        }
        let hidden = cell
            .flags
            .intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER)
            || cell.c.is_control();
        let marks = if hidden {
            &[][..]
        } else {
            cell.zerowidth().unwrap_or_default()
        };
        let c = if hidden { ' ' } else { cell.c };
        if c == ' ' && marks.is_empty() && style.plain_background() {
            continue;
        }
        // Fill skipped spaces only between compatible runs. Never extend an
        // underline or a background over an unpainted gap.
        if let Some(span) = pending.take_if(|s| {
            s.row != row
                || s.style != style
                || (s.end != col && (style.columns() != 1 || !style.plain_background()))
        }) {
            draw(span);
        }
        let span = pending.get_or_insert_with(|| Span {
            row,
            start: col,
            end: col,
            style,
            text: String::new(),
        });
        span.text
            .extend(std::iter::repeat_n(' ', col.saturating_sub(span.end)));
        span.text.push(c);
        span.text.extend(marks);
        span.end = col + style.columns();
    }
    if let Some(span) = pending {
        draw(span);
    }
    caret
}

fn preedit_bounds(
    input: &mut super::input::Composition,
    cursor: Bounds<Pixels>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    // Composition is an overlay. Shape it naturally since it is not part of
    // the terminal grid until the IME commits it.
    let text = input.text().replace(char::is_control, " ");
    let run = TextRun {
        len: text.len(),
        font: font("Consolas"),
        color: rgb(0xffffff).into(),
        ..Default::default()
    };
    let line = window
        .text_system()
        .shape_line(text.into(), px(FONT_SIZE), &[run], None);
    let x = cursor.left().min(bounds.right() - line.width - px(2.));
    let origin = point(x, cursor.top());
    window.paint_quad(fill(
        Bounds::new(origin, size(line.width + px(2.), cursor.size.height)),
        rgb(0x244159),
    ));
    let _ = line.paint(
        origin,
        cursor.size.height,
        TextAlign::Left,
        None,
        window,
        cx,
    );
    let underline = Bounds::new(point(x, cursor.bottom() - px(1.)), size(line.width, px(1.)));
    window.paint_quad(fill(underline, rgb(0x8af1d6)));
    Bounds::new(
        point(input.set_layout(line, origin), cursor.top()),
        size(px(1.5), cursor.size.height),
    )
}

pub(super) fn paint<T: EventListener>(
    term: &Term<T>,
    bounds: Bounds<Pixels>,
    focused: bool,
    preedit: &mut super::input::Composition,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let content = term.renderable_content();
    let cursor = rgb(resolve(content.colors, Color::Named(NamedColor::Cursor)));
    let composing = focused && preedit.is_composing();
    let shape = match content.cursor.shape {
        _ if composing => CursorShape::Beam,
        CursorShape::Hidden => CursorShape::Hidden,
        _ if !focused => CursorShape::HollowBlock,
        shape => shape,
    };
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let caret = spans(content, shape, bounds, |run| run.paint(bounds, window, cx));
        // A cursor below the scrolled viewport has no visible representation.
        let Some(mut caret) = caret else {
            return rect(bounds, 0, 0, 1);
        };
        if composing {
            caret = preedit_bounds(preedit, caret, bounds, window, cx);
        }
        match shape {
            CursorShape::HollowBlock => {
                window.paint_quad(outline(caret, cursor, BorderStyle::Solid))
            }
            CursorShape::Underline => {
                let rect = Bounds::new(
                    point(caret.left(), caret.bottom() - px(2.)),
                    size(caret.size.width, px(2.)),
                );
                window.paint_quad(fill(rect, cursor));
            }
            CursorShape::Beam => {
                let rect = Bounds::new(caret.origin, size(px(1.5), caret.size.height));
                window.paint_quad(fill(rect, cursor));
            }
            CursorShape::Block | CursorShape::Hidden => {}
        }
        caret
    })
}

#[cfg(test)]
mod tests {
    use super::super::screen::{Screen, Size};
    use super::*;
    use alacritty_terminal::{
        grid::Scroll,
        selection::{Selection, SelectionType},
    };

    fn snapshot(screen: &Screen) -> (Vec<Span>, Option<Bounds<Pixels>>) {
        let mut runs = Vec::new();
        let area = Bounds::new(point(px(20.), px(40.)), size(px(160.), px(38.)));
        let caret = spans(
            screen.term.renderable_content(),
            CursorShape::Beam,
            area,
            |span| runs.push(span),
        );
        (runs, caret)
    }

    #[test]
    fn plain_rows_are_sparse_and_runs_respect_grid_widths() {
        let mut screen = Screen::new();
        assert!(snapshot(&screen).0.is_empty());
        screen.feed("a b中文e\u{301}x");
        let (runs, caret) = snapshot(&screen);
        let actual: Vec<_> = runs
            .iter()
            .map(|s| (s.start, s.end, s.text.as_str()))
            .collect();
        assert_eq!(actual, [(0, 3, "a b"), (3, 7, "中文"), (7, 9, "e\u{301}x")]);
        assert_eq!(caret.unwrap().origin, point(px(92.), px(40.)));
    }

    #[test]
    fn resolve_truecolor_indexed_inverse_and_concealed_text() {
        assert_eq!(palette(16), 0);
        assert_eq!(palette(231), 0xffffff);
        assert_eq!(palette(232), 0x080808);
        assert_eq!(palette(255), 0xeeeeee);
        assert_eq!(palette(usize::MAX), FOREGROUND);
        let mut screen = Screen::new();
        screen.feed("\x1b[38;2;1;2;3;48;5;196;7;1;4mab\x1b[0;8mhidden");
        let (runs, _) = snapshot(&screen);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "ab");
        assert_eq!((runs[0].style.fg, runs[0].style.bg), (0xff0000, 0x010203));
        assert!(runs[0].style.flags.contains(Flags::BOLD | Flags::UNDERLINE));
    }

    #[test]
    fn scrolled_wide_selection_paints_both_columns_and_no_offscreen_cursor() {
        let mut screen = Screen::new();
        screen.resize(Size { cols: 20, rows: 2 });
        screen.feed("中文\r\nmiddle\r\nbottom");
        screen.term.scroll_display(Scroll::Delta(1));
        let (p, side) = screen.hit(1., 0.);
        let mut selection = Selection::new(SelectionType::Simple, p, side);
        let (p, side) = screen.hit(1.9 * CELL_WIDTH, 0.);
        selection.update(p, side);
        screen.term.selection = Some(selection);
        let (runs, caret) = snapshot(&screen);
        assert_eq!(runs.len(), 3);
        assert_eq!((runs[0].row, runs[0].start, runs[0].end), (0, 0, 2));
        assert_ne!(runs[0].style.bg, BACKGROUND);
        assert_eq!(runs[1].style.bg, BACKGROUND);
        assert_eq!(runs[2].text, "middle");
        assert!(caret.is_none());
    }
}
