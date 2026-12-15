//! WebView2 lives on the GPUI STA. No nested message pump and no call back into
//! GPUI from a COM callback. The browser consumes messages on its next tick.
use std::{
    cell::Cell,
    rc::Rc,
    sync::mpsc::{self, Receiver, Sender},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{HSTRING, Interface, PCWSTR, PWSTR, Result as WinResult},
};

pub enum Message {
    Text(String),
    Failed(String),
    Opened(ICoreWebView2Controller, ICoreWebView2),
}

pub struct Surface {
    events: Receiver<Message>,
    alive: Rc<Cell<bool>>,
    controller: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    bounds: Option<RECT>,
    visible: bool,
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.alive.set(false);
        if let Some((controller, _)) = self.controller.take() {
            unsafe {
                let _ = controller.Close();
            }
        }
    }
}

fn page(check: bool) -> WinResult<HSTRING> {
    let mut guid = windows_sys::core::GUID::from_u128(0);
    unsafe {
        windows::core::HRESULT(windows_sys::Win32::System::Com::CoCreateGuid(&mut guid)).ok()?
    };
    let nonce = format!(
        "{:08x}{:04x}{:04x}{:016x}",
        guid.data1,
        guid.data2,
        guid.data3,
        u64::from_ne_bytes(guid.data4)
    );
    let css = include_str!("../../../src/Atlas/Terminal/xterm.css");
    let mut html = format!(
        r#"<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; base-uri 'none'">
<style>{css}
body {{margin:0;padding:9px 12px;height:100vh;box-sizing:border-box;overflow:hidden;background:#111827}}
</style><body>"#
    );
    for script in [
        include_str!("../../../src/Atlas/Terminal/xterm.js"),
        include_str!("../../../src/Atlas/Terminal/addon-fit.js"),
        include_str!("../../../src/Atlas/Terminal/bridge.js"),
        // The shared bridge queues each write first. A zero-byte trailing write
        // acknowledges that batch only when xterm has consumed it.
        "host.addEventListener('message', ({data}) => { if (data.startsWith('w')) term.write('', () => host.postMessage('ack')); });",
        if check {
            include_str!("../../../checks/ModernUIBench/terminal-check.js")
        } else {
            ""
        },
    ] {
        html.push_str(&format!("<script nonce=\"{nonce}\">{script}\n</script>"));
    }
    html.push_str("</body>");
    Ok(HSTRING::from(html))
}

fn report(sender: &Sender<Message>, result: WinResult<()>) {
    if let Err(err) = result {
        let _ = sender.send(Message::Failed(err.to_string()));
    }
}

fn configure(
    controller: &ICoreWebView2Controller,
    tx: &Sender<Message>,
    check: bool,
) -> WinResult<ICoreWebView2> {
    unsafe {
        controller.SetIsVisible(false)?;
        controller
            .cast::<ICoreWebView2Controller2>()?
            .SetDefaultBackgroundColor(COREWEBVIEW2_COLOR {
                A: 255,
                R: 17,
                G: 24,
                B: 39,
            })?;
        controller
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        let web = controller.CoreWebView2()?;
        let settings = web.Settings()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        let mut token = 0;
        let mut first = true;
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut url = PWSTR::null();
                    args.Uri(&mut url)?;
                    let url = take_pwstr(url);
                    let allow =
                        first && (url.starts_with("data:text/html;") || url == "about:blank");
                    first = false;
                    args.SetCancel(!allow)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        let failed = tx.clone();
        web.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                let _ = failed.send(Message::Failed("WebView2 进程已停止".into()));
                Ok(())
            })),
            &mut token,
        )?;
        let incoming = tx.clone();
        web.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut text = PWSTR::null();
                    args.TryGetWebMessageAsString(&mut text)?;
                    let _ = incoming.send(Message::Text(take_pwstr(text)));
                }
                Ok(())
            })),
            &mut token,
        )?;
        web.NavigateToString(&page(check)?)?;
        Ok(web)
    }
}

impl Surface {
    pub fn open(hwnd: isize, check: bool) -> std::result::Result<Self, String> {
        let folder = std::env::var_os("LOCALAPPDATA").ok_or("缺少本地应用数据目录")?;
        let folder = std::path::PathBuf::from(folder)
            .join("Atlas")
            .join("GPUI-lab")
            .join("WebView2");
        let (tx, events) = mpsc::channel();
        let alive = Rc::new(Cell::new(true));
        let active = alive.clone();
        let handler =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                if !active.get() {
                    return Ok(());
                }
                let sender = tx.clone();
                let create = move || -> WinResult<()> {
                    result?;
                    let env = env.ok_or(E_POINTER)?;
                    let callback = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                        move |res, controller| {
                            let attach = || -> WinResult<()> {
                                res?;
                                let controller = controller.ok_or(E_POINTER)?;
                                if !active.get() {
                                    return unsafe { controller.Close() };
                                }
                                match configure(&controller, &sender, check) {
                                    Ok(web) => {
                                        let _ = sender.send(Message::Opened(controller, web));
                                        Ok(())
                                    }
                                    Err(err) => {
                                        unsafe {
                                            let _ = controller.Close();
                                        }
                                        Err(err)
                                    }
                                }
                            };
                            report(&sender, attach());
                            Ok(())
                        },
                    ));
                    unsafe { env.CreateCoreWebView2Controller(HWND(hwnd as _), &callback) }
                };
                report(&tx, create());
                Ok(())
            }));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(folder.as_os_str()),
                None,
                &handler,
            )
        }
        .map_err(|e| e.to_string())?;
        Ok(Self {
            events,
            alive,
            controller: None,
            bounds: None,
            visible: true,
        })
    }

    pub fn next(&self) -> Option<Message> {
        self.events.try_recv().ok()
    }

    pub fn attach(
        &mut self,
        controller: ICoreWebView2Controller,
        web: ICoreWebView2,
    ) -> WinResult<()> {
        self.controller = Some((controller, web));
        self.apply()
    }

    fn apply(&self) -> WinResult<()> {
        if let Some((controller, _)) = &self.controller {
            unsafe {
                if let Some(bounds) = self.bounds {
                    controller.SetBounds(bounds)?;
                }
                controller.SetIsVisible(self.bounds.is_some() && self.visible)?;
            }
        }
        Ok(())
    }

    pub fn layout(&mut self, rect: RECT) -> WinResult<()> {
        if self.bounds != Some(rect) {
            self.bounds = Some(rect);
            self.apply()?;
        }
        Ok(())
    }

    pub fn show(&mut self, visible: bool) -> WinResult<()> {
        self.visible = visible;
        self.apply()
    }

    pub fn focus(&self) -> WinResult<()> {
        if let Some((controller, _)) = &self.controller {
            unsafe {
                controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
            }
            self.post("f")?;
        }
        Ok(())
    }

    pub fn post(&self, text: &str) -> WinResult<()> {
        if let Some((_, web)) = &self.controller {
            unsafe {
                web.PostWebMessageAsString(&HSTRING::from(text))?;
            }
        }
        Ok(())
    }
}
