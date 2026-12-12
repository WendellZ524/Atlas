use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::*, WindowsAndMessaging::*},
};

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
pub fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, msg, w, l) }
}
pub fn title(h: HWND, s: impl AsRef<OsStr>) {
    unsafe {
        SetWindowTextW(h, wide(s).as_ptr());
    }
}
pub fn value(h: HWND) -> OsString {
    unsafe {
        let mut s = vec![0; GetWindowTextLengthW(h) as usize + 1];
        let n = GetWindowTextW(h, s.as_mut_ptr(), s.len() as _);
        OsString::from_wide(&s[..n as usize])
    }
}
pub fn equal_name(a: &OsStr, b: &OsStr) -> bool {
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    if a == b {
        return true;
    }
    let (a, b) = (wide(a), wide(b));
    unsafe { CompareStringOrdinal(a.as_ptr(), -1, b.as_ptr(), -1, 1) == CSTR_EQUAL }
}
pub fn rect(h: HWND) -> RECT {
    unsafe {
        let mut r = std::mem::zeroed();
        GetClientRect(h, &mut r);
        r
    }
}
pub fn yes(h: HWND, msg: &str) -> bool {
    unsafe {
        MessageBoxW(
            h,
            wide(msg).as_ptr(),
            wide("Atlas 文件工作台").as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
        ) == IDYES
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Command(i32, u32),
    Double(i32, i32),
    Sort(i32),
    Selection(i32),
    Tab,
    Resize,
    Close,
    Map(usize),
}
thread_local! {
    static EVENTS:RefCell<Vec<Action>>=const {RefCell::new(Vec::new())};
    static ROWS:RefCell<HashMap<usize,Rc<dyn Fn(usize,i32)->OsString>>>=RefCell::default();
}
pub fn emit(a: Action) {
    EVENTS.with(|e| e.borrow_mut().push(a))
}
pub fn actions() -> Vec<Action> {
    EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}
pub fn rows(h: HWND, n: usize, cell: impl Fn(usize, i32) -> OsString + 'static) {
    ROWS.with(|r| r.borrow_mut().insert(h as usize, Rc::new(cell)));
    send(h, LVM_SETITEMCOUNT, n, 0);
    unsafe {
        InvalidateRect(h, null(), 0);
    }
}
pub fn selected(h: HWND) -> Vec<usize> {
    let mut result = vec![];
    let mut i = usize::MAX;
    loop {
        let next = send(h, LVM_GETNEXTITEM, i, LVNI_SELECTED as _);
        if next < 0 {
            break;
        }
        i = next as _;
        result.push(i);
    }
    result
}
pub fn select(h: HWND, idx: usize, on: bool) {
    unsafe {
        let mut item: LVITEMW = std::mem::zeroed();
        item.stateMask = LVIS_SELECTED;
        item.state = if on { LVIS_SELECTED } else { 0 };
        send(h, LVM_SETITEMSTATE, idx, &item as *const _ as _);
    }
}
pub fn focus_row(h: HWND, idx: usize) {
    select(h, idx, true);
    send(h, LVM_ENSUREVISIBLE, idx, 0);
}
pub fn combo_index(h: HWND) -> usize {
    send(h, CB_GETCURSEL, 0, 0) as usize
}
pub fn combo_values(h: HWND, values: &[&str]) {
    send(h, CB_RESETCONTENT, 0, 0);
    for v in values {
        send(h, CB_ADDSTRING, 0, wide(v).as_ptr() as _);
    }
    send(h, CB_SETCURSEL, 0, 0);
}
pub fn check(h: HWND) -> bool {
    send(h, BM_GETCHECK, 0, 0) == 1
}
pub fn enabled(h: HWND, on: bool) {
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h, on as _);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_COMMAND => {
                emit(Action::Command((w & 65535) as _, (w >> 16) as _));
                0
            }
            WM_NOTIFY if l != 0 => {
                let hdr = &*(l as *const NMHDR);
                let id = hdr.idFrom as i32;
                match hdr.code {
                    LVN_GETDISPINFOW => {
                        let item = &mut (*(l as *mut NMLVDISPINFOW)).item;
                        if item.mask & LVIF_TEXT != 0
                            && !item.pszText.is_null()
                            && item.cchTextMax > 0
                        {
                            ROWS.with(|r| {
                                let rows = r.borrow();
                                let text = rows
                                    .get(&(hdr.hwndFrom as usize))
                                    .map(|get| get(item.iItem as usize, item.iSubItem))
                                    .unwrap_or_default();
                                let cap = item.cchTextMax as usize - 1;
                                let mut len = 0;
                                for unit in text.encode_wide().take(cap) {
                                    *item.pszText.add(len) = unit;
                                    len += 1
                                }
                                *item.pszText.add(len) = 0;
                            });
                        }
                    }
                    NM_DBLCLK => {
                        emit(Action::Double(id, (*(l as *const NMITEMACTIVATE)).iItem));
                    }
                    LVN_COLUMNCLICK if id == 110 => {
                        emit(Action::Sort((*(l as *const NMLISTVIEW)).iSubItem));
                    }
                    LVN_ITEMCHANGED if id == 401 || id == 209 || id == 308 => {
                        emit(Action::Selection(id))
                    }
                    TCN_SELCHANGE => emit(Action::Tab),
                    _ => (),
                }
                0
            }
            WM_SIZE => {
                emit(Action::Resize);
                0
            }
            #[cfg(feature = "sibling-copy-lab")]
            WM_DEVICECHANGE => {
                crate::storage::invalidate_copy_media();
                DefWindowProcW(h, msg, w, l)
            }
            WM_CLOSE => {
                emit(Action::Close);
                0
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(l as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: 840, y: 550 };
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

pub struct Window {
    pub h: HWND,
    items: HashMap<i32, HWND>,
    pub scale: f32,
    pub font: HFONT,
}

impl Window {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let init = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as _,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES | ICC_PROGRESS_CLASS,
            };
            InitCommonControlsEx(&init);
            let instance = GetModuleHandleW(null());
            let name = wide("AtlasRustDesktop");
            let mut icon = LoadIconW(instance, 101usize as *const u16);
            if icon.is_null() {
                icon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_WINDOW + 1) as _,
                hIcon: icon,
                ..std::mem::zeroed()
            };
            RegisterClassW(&class);
            let h = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                name.as_ptr(),
                wide("Atlas 文件工作台 · Rust").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1120,
                780,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if h.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let dc = GetDC(h);
            let scale = (GetDeviceCaps(dc, LOGPIXELSX as i32) as f32 / 96.).max(1.);
            ReleaseDC(h, dc);
            let font = CreateFontW(
                -(16. * scale) as i32,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                wide("Microsoft YaHei UI").as_ptr(),
            );
            Ok(Self {
                h,
                items: HashMap::new(),
                scale,
                font,
            })
        }
    }
    pub fn get(&self, id: i32) -> HWND {
        self.items[&id]
    }
    pub fn add(&mut self, id: i32, class: &str, caption: &str, style: u32) -> Result<HWND, String> {
        unsafe {
            let edge = if class == "Edit" || class == "SysListView32" {
                WS_EX_CLIENTEDGE
            } else {
                0
            };
            let h = CreateWindowExW(
                edge,
                wide(class).as_ptr(),
                wide(caption).as_ptr(),
                WS_CHILD | style,
                0,
                0,
                1,
                1,
                self.h,
                id as usize as _,
                GetModuleHandleW(null()),
                null(),
            );
            if h.is_null() {
                return Err(format!(
                    "无法创建 {class}：{}",
                    std::io::Error::last_os_error()
                ));
            }
            send(h, WM_SETFONT, self.font as _, 0);
            self.items.insert(id, h);
            Ok(h)
        }
    }
    pub fn button(&mut self, id: i32, t: &str) -> Result<(), String> {
        self.add(id, "Button", t, WS_TABSTOP)?;
        Ok(())
    }
    pub fn label(&mut self, id: i32, t: &str) -> Result<(), String> {
        self.add(id, "Static", t, 0)?;
        Ok(())
    }
    pub fn edit(&mut self, id: i32, hint: &str) -> Result<(), String> {
        let h = self.add(id, "Edit", "", ES_AUTOHSCROLL as u32 | WS_TABSTOP)?;
        send(h, EM_SETCUEBANNER, 1, wide(hint).as_ptr() as _);
        Ok(())
    }
    pub fn combo(&mut self, id: i32, values: &[&str]) -> Result<(), String> {
        let h = self.add(
            id,
            "ComboBox",
            "",
            CBS_DROPDOWNLIST as u32 | WS_VSCROLL | WS_TABSTOP,
        )?;
        combo_values(h, values);
        Ok(())
    }
    pub fn list(&mut self, id: i32, cols: &[(&str, i32)], multi: bool) -> Result<(), String> {
        let h = self.add(
            id,
            "SysListView32",
            "",
            WS_TABSTOP
                | LVS_REPORT
                | LVS_OWNERDATA
                | LVS_SHOWSELALWAYS
                | if multi { 0 } else { LVS_SINGLESEL },
        )?;
        send(
            h,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP) as _,
        );
        for (index, (label, width)) in cols.iter().enumerate() {
            unsafe {
                let text = wide(label);
                let mut c: LVCOLUMNW = std::mem::zeroed();
                c.mask = LVCF_WIDTH | LVCF_TEXT | LVCF_SUBITEM;
                c.iSubItem = index as _;
                c.cx = (*width as f32 * self.scale) as _;
                c.pszText = text.as_ptr() as _;
                send(h, LVM_INSERTCOLUMNW, index, &c as *const _ as _);
            }
        }
        unsafe {
            SetWindowTheme(h, wide("Explorer").as_ptr(), null());
        }
        Ok(())
    }
    pub fn view(&self, page: i32) {
        for (&id, &h) in &self.items {
            unsafe {
                ShowWindow(
                    h,
                    if id < 100 || id / 100 == page + 1 {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
            }
        }
    }
    pub fn at(&self, id: i32, x: i32, y: i32, w: i32, h: i32) {
        let p = |v: i32| (v as f32 * self.scale).round() as i32;
        unsafe {
            MoveWindow(self.get(id), p(x), p(y), p(w.max(1)), p(h.max(1)), 1);
        }
    }
    pub fn dims(&self) -> (i32, i32) {
        let r = rect(self.h);
        (
            (r.right as f32 / self.scale) as i32,
            (r.bottom as f32 / self.scale) as i32,
        )
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        ROWS.with(|r| r.borrow_mut().clear());
        unsafe {
            DeleteObject(self.font);
        }
    }
}
