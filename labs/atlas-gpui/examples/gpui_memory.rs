// Run with cargo run --release --example gpui_memory. Output is CSV.
// This probe uses the Atlas GPUI dependencies but loads no filesystem model.
use gpui::*;
use std::{rc::Rc, time::Duration};

// PROCESS_MEMORY_COUNTERS_EX for the current process only.
fn sample(label: &str) {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        peak: usize,
        working: usize,
        pool_peak: usize,
        pool: usize,
        nonpaged_peak: usize,
        nonpaged: usize,
        pagefile: usize,
        pagefile_peak: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(h: *mut std::ffi::c_void, c: *mut Counters, len: u32) -> i32;
    }
    let mut c = Counters {
        size: size_of::<Counters>() as u32,
        ..Default::default()
    };
    // SAFETY: c has the full extended counter layout and is writable for c.size bytes.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            &mut c,
            c.size,
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
    println!(
        "{label},{},{},{},{}",
        c.private, c.working, c.pagefile_peak, c.peak
    );
}

struct Probe {
    stage: u8,
    painted: u8,
}
impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.painted = self.stage;
        let mut d = div()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x193137))
            .flex()
            .flex_col();
        if self.stage >= 1 {
            d = d
                .child(
                    div()
                        .font_family("Microsoft YaHei UI")
                        .text_size(px(13.))
                        .child("文件    选择   桌面   文档   图片    分析空间   复制    下载"),
                )
                .child(
                    div()
                        .font_family("Segoe UI")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child("Atlas  File manager"),
                )
                .child(
                    div()
                        .font_family("Segoe Fluent Icons")
                        .text_size(px(16.))
                        .child("\u{e80f} \u{eda2} \u{e7f4} \u{e81e} \u{e896} \u{eb9f} \u{e756}"),
                );
        }
        if self.stage >= 2 {
            for i in 0..16 {
                d = d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(10.))
                        .h(px(29.))
                        .font_family("Microsoft YaHei UI")
                        .text_size(px(13.))
                        .child(
                            div()
                                .font_family("Segoe Fluent Icons")
                                .text_size(px(16.))
                                .child("\u{e8a5}"),
                        )
                        .child(format!("file_{i:08}.txt"))
                        .child("2026-12-21 23:00")
                        .child("0 B"),
                );
            }
        }
        d
    }
}
fn main() {
    println!("stage,privateBytes,workingSetBytes,peakCommitBytes,peakWorkingSetBytes");
    sample("start");
    let platform = gpui_platform_windows::WindowsPlatform::new(false).unwrap();
    sample("platform");
    let app = Application::with_platform(Rc::new(platform));
    sample("application");
    app.run(move |cx| {
        sample("gpu");
        let bounds = Bounds::centered(None, size(px(1240.), px(810.)), cx);
        let win = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: false,
                window_min_size: Some(size(px(830.), px(540.))),
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("Atlas GPUI memory probe");
                sample("prepaint");
                cx.new(|_| Probe {
                    stage: 0,
                    painted: 255,
                })
            },
        );
        let executor = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            let win = win.await.unwrap();
            for (stage, label) in ["empty", "threefonts", "rows16"].iter().enumerate() {
                if stage > 0 {
                    win.update(cx, |this, _, cx| {
                        this.stage = stage as u8;
                        cx.notify();
                    })
                    .unwrap();
                }
                executor.timer(Duration::from_millis(750)).await;
                let painted = win.update(cx, |this, _, _| this.painted).unwrap();
                assert_eq!(painted, stage as u8);
                sample(label);
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
