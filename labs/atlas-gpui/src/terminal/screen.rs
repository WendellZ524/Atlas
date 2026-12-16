//! Only the terminal parser sees PTY bytes. Navigation comes from the independent
//! prompt channel. Escape sequences cannot read or replace the OS clipboard.
use super::paint::{CELL_HEIGHT, CELL_WIDTH, palette};
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::Dimensions,
    index::{Column, Point, Side},
    term::{Config, Osc52, TermMode, viewport_to_point},
    vte::ansi::{Processor, Rgb},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    pub fn fit(width: f32, height: f32) -> Self {
        Self {
            cols: ((width / CELL_WIDTH) as u16).clamp(2, 1000),
            rows: ((height / CELL_HEIGHT) as u16).clamp(1, 1000),
        }
    }

    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows,
            num_cols: self.cols,
            cell_width: CELL_WIDTH as u16,
            cell_height: CELL_HEIGHT as u16,
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

// Keep replies on the same thread as the parser. Never interpret them as user
// input (which would scroll to the bottom and cancel the selection).
pub(super) struct Replies {
    size: Cell<Size>,
    data: RefCell<String>,
}
#[derive(Clone)]
pub(super) struct Listener(Rc<Replies>);
impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let text = match event {
            Event::PtyWrite(text) => text,
            Event::TextAreaSizeRequest(format) => format(self.0.size.get().window()),
            Event::ColorRequest(index, format) => {
                let [_, r, g, b] = palette(index).to_be_bytes();
                format(Rgb { r, g, b })
            }
            _ => return,
        };
        let mut out = self.0.data.borrow_mut();
        if out.len() + text.len() <= 65536 {
            out.push_str(&text);
        }
    }
}

pub(super) struct Screen {
    pub term: Term<Listener>,
    parser: Processor,
    listener: Listener,
}

impl Screen {
    pub fn new() -> Self {
        let size = Size { cols: 96, rows: 25 };
        let listener = Listener(Rc::new(Replies {
            size: Cell::new(size),
            data: RefCell::default(),
        }));
        let config = Config {
            scrolling_history: 5000,
            osc52: Osc52::Disabled,
            ..Default::default()
        };
        Self {
            term: Term::new(config, &size, listener.clone()),
            parser: Processor::new(),
            listener,
        }
    }

    pub fn size(&self) -> Size {
        self.listener.0.size.get()
    }

    pub fn resize(&mut self, size: Size) -> bool {
        if size == self.size() {
            return false;
        }
        self.listener.0.size.set(size);
        self.term.resize(size);
        true
    }

    pub fn feed(&mut self, vt: &str) {
        self.parser.advance(&mut self.term, vt.as_bytes());
    }

    pub fn flush_timeout(&mut self) -> bool {
        if self
            .parser
            .sync_timeout()
            .sync_timeout()
            .is_some_and(|t| t <= Instant::now())
        {
            self.parser.stop_sync(&mut self.term);
            return true;
        }
        false
    }

    pub fn replies(&self) -> String {
        self.listener.0.data.take()
    }

    pub fn hit(&self, x: f32, y: f32) -> (Point, Side) {
        let size = self.size();
        let col = (x / CELL_WIDTH).clamp(0., size.cols as f32 - 0.01);
        let row = ((y / CELL_HEIGHT) as usize).min(size.screen_lines() - 1);
        let side = if col.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        let cell = Point::new(row, Column(col as usize));
        (
            viewport_to_point(self.term.grid().display_offset(), cell),
            side,
        )
    }

    pub fn paste(&self, text: &str) -> Result<String, &'static str> {
        let too_long = "粘贴内容超过 64 KiB，未发送";
        if text.len() > 65536 {
            return Err(too_long);
        }
        let clean = text
            .replace("\r\n", "\n")
            .replace(['\0', '\x1b', '\u{9b}'], "");
        if clean.is_empty() {
            return Ok(clean);
        }
        let data = if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{clean}\x1b[201~")
        } else {
            clean.replace('\n', "\r")
        };
        if data.len() > 65536 {
            return Err(too_long);
        }
        Ok(data)
    }

    // Explicit test mode exposes only synthetic output markers and screen rows.
    pub fn marker(&self) -> (String, usize) {
        for row in (0..self.size().screen_lines()).rev() {
            let (start, _) = self.hit(0., row as f32 * CELL_HEIGHT);
            if self.term.grid()[start].c != 'A' {
                continue;
            }
            let line = self
                .term
                .bounds_to_string(start, Point::new(start.line, self.term.last_column()));
            let text = line.trim_end();
            if text.starts_with("ATLAS_")
                && text.len() <= 40
                && text
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_' || c == b' ')
            {
                return (text.to_owned(), row);
            }
        }
        ("-".into(), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{
        grid::Scroll,
        selection::{Selection, SelectionType},
        term::cell::Flags,
    };
    #[test]
    fn output_updates_the_grid_and_keeps_combining_and_wide_cells() {
        let mut screen = Screen::new();
        screen.feed("\x1b[3");
        screen.feed("1m中e\u{301}\x1b[m\r\nATLAS_READY");
        assert_eq!(screen.marker().0, "ATLAS_READY");
        let (p, _) = screen.hit(0., 0.);
        assert!(screen.term.grid()[p].flags.contains(Flags::WIDE_CHAR));
        let (q, _) = screen.hit(2. * CELL_WIDTH, 0.);
        assert_eq!(screen.term.bounds_to_string(p, q), "中e\u{301}");
        screen.feed("\r\x1b[2KATLAS_NEXT");
        assert_eq!(screen.marker().0, "ATLAS_NEXT");
    }

    #[test]
    fn replies_to_device_queries_without_clipboard_access() {
        let mut s = Screen::new();
        s.feed("\x1b]52;c;?\x07\x1b]52;c;YWJj\x07");
        assert_eq!(s.replies(), "");
        s.feed("\x1b[6n");
        assert_eq!(s.replies(), "\x1b[1;1R");
    }

    #[test]
    fn paste_follows_shell_mode_and_cannot_inject_end_marker() {
        let mut s = Screen::new();
        assert_eq!(s.paste("x\r\ny").unwrap(), "x\ry");
        s.feed("\x1b[?2004h");
        assert_eq!(
            s.paste("x\r\ny\x1b[201~").unwrap(),
            "\x1b[200~x\ny[201~\x1b[201~"
        );
        assert!(s.paste(&"x".repeat(65536)).is_err());
    }

    #[test]
    fn selection_uses_scrolled_rows_and_clamps_to_viewport() {
        let mut s = Screen::new();
        s.resize(Size { cols: 16, rows: 2 });
        s.feed("old\r\nmiddle\r\nnew");
        s.term.scroll_display(Scroll::Delta(1));
        let (start, side) = s.hit(-1., -4.);
        let mut selection = Selection::new(SelectionType::Simple, start, side);
        let (end, side) = s.hit(2.9 * CELL_WIDTH, 0.);
        selection.update(end, side);
        s.term.selection = Some(selection);
        assert_eq!(s.term.selection_to_string().as_deref(), Some("old"));
        assert_eq!(s.hit(1e6, 1e6).0.column, Column(15));
    }
}
