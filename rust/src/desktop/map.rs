use super::native::{Action, emit, rect, wide};
use std::cell::RefCell;
use std::ffi::OsString;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

pub struct Tile {
    pub id: Option<usize>,
    pub label: OsString,
    pub size: u64,
}
thread_local! {static TILES:RefCell<Vec<Tile>>=const{RefCell::new(Vec::new())};}
pub fn set(h: HWND, tiles: Vec<Tile>) {
    TILES.with(|t| *t.borrow_mut() = tiles);
    unsafe {
        InvalidateRect(h, null(), 1);
    }
}
fn split(tiles: &[Tile], bounds: RECT, visit: &mut impl FnMut(&Tile, RECT)) {
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top || tiles.is_empty() {
        return;
    }
    if tiles.len() == 1 {
        visit(&tiles[0], bounds);
        return;
    }
    let total = tiles.iter().map(|t| t.size as f64).sum::<f64>();
    if total == 0. {
        return;
    }
    let mut left = tiles[0].size as f64;
    let mut i = 1;
    while i + 1 < tiles.len()
        && (left + tiles[i].size as f64 - total / 2.).abs() < (left - total / 2.).abs()
    {
        left += tiles[i].size as f64;
        i += 1
    }
    let (mut a, mut b) = (bounds, bounds);
    if bounds.right - bounds.left >= bounds.bottom - bounds.top {
        a.right = bounds.left + ((bounds.right - bounds.left) as f64 * left / total).round() as i32;
        b.left = a.right;
    } else {
        a.bottom = bounds.top + ((bounds.bottom - bounds.top) as f64 * left / total).round() as i32;
        b.top = a.bottom;
    }
    split(&tiles[..i], a, visit);
    split(&tiles[i..], b, visit);
}
const PALETTE: [u32; 8] = [
    0x644327, 0x887c31, 0x8f6b3f, 0x765c62, 0x6c7751, 0x956c53, 0x635d39, 0x655177,
];
unsafe extern "system" fn proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(h, &mut ps);
                let bounds = rect(h);
                FillRect(dc, &bounds, GetSysColorBrush(COLOR_WINDOW));
                SetBkMode(dc, TRANSPARENT as _);
                SetTextColor(dc, 0xffffff);
                let font = super::native::send(GetParent(h), WM_GETFONT, 0, 0);
                let old = SelectObject(
                    dc,
                    if font == 0 {
                        GetStockObject(DEFAULT_GUI_FONT)
                    } else {
                        font as _
                    },
                );
                TILES.with(|tiles| {
                    split(&tiles.borrow(), bounds, &mut |tile, mut r| {
                        r.bottom -= 1;
                        r.right -= 1;
                        let brush = CreateSolidBrush(PALETTE[tile.id.unwrap_or(0) % PALETTE.len()]);
                        FillRect(dc, &r, brush);
                        DeleteObject(brush);
                        if r.right - r.left > 40 && r.bottom - r.top > 18 {
                            r.left += 5;
                            r.top += 3;
                            r.right -= 4;
                            let label = wide(&tile.label);
                            DrawTextW(
                                dc,
                                label.as_ptr(),
                                -1,
                                &mut r,
                                DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                            );
                            if r.bottom - r.top > 38 {
                                r.top += 20;
                                let amount = wide(super::size(tile.size));
                                DrawTextW(
                                    dc,
                                    amount.as_ptr(),
                                    -1,
                                    &mut r,
                                    DT_SINGLELINE | DT_END_ELLIPSIS,
                                );
                            }
                        }
                    })
                });
                SelectObject(dc, old);
                EndPaint(h, &ps);
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = ((l as i16) as i32, ((l >> 16) as i16) as i32);
                TILES.with(|tiles| {
                    split(&tiles.borrow(), rect(h), &mut |tile, r| {
                        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
                            if let Some(id) = tile.id {
                                emit(Action::Map(id));
                            }
                        }
                    })
                });
                0
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}
pub fn register() {
    unsafe {
        let name = wide("AtlasRustTreemap");
        let c = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: name.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            ..std::mem::zeroed()
        };
        RegisterClassW(&c);
    }
}
