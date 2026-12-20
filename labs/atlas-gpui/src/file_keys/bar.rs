use super::{Browser, Engine, Existing, Progress, native_handle, paste};
use crate::places::bytes;
use gpui::{prelude::*, *};
use std::sync::atomic::Ordering;

const INK: u32 = 0x1a343b;
const MUTED: u32 = 0x526e75;
const TEAL: u32 = 0x007668;
const RED: u32 = 0xb03928;

fn chip(text: &'static str, active: bool) -> Div {
    div()
        .flex_none()
        .rounded(px(5.))
        .px(px(8.))
        .py(px(4.))
        .text_color(rgb(if active { 0xffffff } else { INK }))
        .bg(rgb(if active { TEAL } else { 0xffffff }))
        .hover(|s| s.bg(rgb(if active { 0x006155 } else { 0xd8efeb })))
        .cursor_pointer()
        .child(text)
}

fn describe(progress: &Progress, engine: Engine) -> String {
    if progress.phase.is_empty() {
        "正在检查所选项目…".to_owned()
    } else if engine == Engine::Robocopy {
        format!(
            "{}  ·  {}/{} 批",
            progress.phase, progress.completed_batches, progress.total_batches
        )
    } else if progress.phase == "枚举中" {
        format!("枚举中  ·  已发现 {}", bytes(progress.total_bytes))
    } else {
        format!(
            "{}  ·  {} / {}  ·  {} 个文件",
            progress.phase,
            bytes(progress.accounted_bytes),
            bytes(progress.total_bytes),
            progress.files
        )
    }
}

impl Browser {
    // Replacement is a separate, one-shot command. Neither Ctrl+V nor the
    // opposite-pane command inherits permission to replace an existing file.
    fn confirm_paste(
        &mut self,
        existing: Existing,
        restartable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ready_for_copy(cx) {
            return;
        }
        let task = match native_handle(window).and_then(|hwnd| paste(&self.path, hwnd)) {
            Ok(task) => task,
            Err(message) => {
                self.error = Some(message);
                cx.notify();
                return;
            }
        };
        let mut options = self.transfer.options.clone();
        options.existing = existing;
        options.restartable = restartable;
        let action = match existing {
            Existing::Update if restartable => "续传并更新",
            Existing::Update => "差异更新",
            Existing::Overwrite => "覆盖同名文件",
            Existing::Skip => return,
        };
        let policy = if existing == Existing::Update {
            "大小或修改时间不同的同名文件会被替换，即使目标更新。"
        } else {
            "所有同名文件都会被替换，即使目标更新。"
        };
        let engine = if options.engine == Engine::Robocopy {
            "Robocopy 直接写入，中断后可能留下部分文件。"
        } else {
            "安全复制按文件替换，已完成的替换不能撤销。"
        };
        let paths = &task.batch.paths;
        let mut names = paths
            .iter()
            .take(4)
            .map(|p| p.file_name().unwrap().to_string_lossy())
            .collect::<Vec<_>>()
            .join("、");
        if paths.len() > 4 {
            names.push('…');
        }
        let detail = format!(
            "来源　{}\n选中　{names}（共 {} 项）\n目标　{}\n\n{policy}\n{engine}",
            paths[0].parent().unwrap().display(),
            paths.len(),
            task.directory.display()
        );
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("确定要{action}吗？"),
            Some(&detail),
            &[PromptButton::cancel("取消"), PromptButton::new(action)],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(1)) {
                return;
            }
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if !this.ready_for_copy(cx) {
                        return;
                    }
                    if native_handle(window).is_ok_and(|hwnd| task.still_selected(hwnd, &this.path))
                    {
                        this.start_copy(task, options, window, cx);
                    } else {
                        this.error = Some("剪贴板或目标已改变，请重新确认。".into());
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(crate) fn toggle_transfer(&mut self, cx: &mut Context<Self>) {
        self.transfer.expanded = !self.transfer.expanded;
        cx.notify();
    }

    pub(crate) fn transfer_probe(&self) -> String {
        let state = &self.transfer;
        if !state.expanded {
            return String::new();
        }
        format!(
            " | transfer={:?} verify={} copying={} failed={}",
            state.options.engine, state.options.verify, self.copying, state.failed
        )
    }

    pub(crate) fn transfer_bar(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.transfer;
        if state.running.is_none() && !state.expanded {
            return div();
        }
        let panel = div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(rgb(0xf3f7f7))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .p(px(8.))
            .gap(px(5.))
            .mb(px(5.));
        let row = div().flex().w_full().min_w_0().items_center().gap(px(6.));
        let robo = state.options.engine == Engine::Robocopy;
        if let Some(running) = &state.running {
            let progress = running.progress.lock().unwrap();
            let stopping = running.stop.load(Ordering::Relaxed);
            let fraction = if robo {
                (progress.completed_batches, progress.total_batches)
            } else {
                (progress.accounted_bytes, progress.total_bytes)
            };
            return panel
                .child(
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(INK))
                            .child(describe(&progress, state.options.engine)),
                    )
                    .child(
                        chip(
                            if stopping {
                                "正在取消…"
                            } else {
                                "取消复制"
                            },
                            false,
                        )
                        .id("cancel-transfer")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(current) = &this.transfer.running {
                                current.stop.store(true, Ordering::Relaxed);
                                cx.notify();
                            }
                        })),
                    ),
                )
                .when(fraction.1 > 0 && progress.phase != "枚举中", |panel| {
                    let ratio = (fraction.0 as f64 / fraction.1 as f64).min(1.) as f32;
                    panel.child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .bg(rgb(0xd6e2e3))
                            .child(div().h_full().w(relative(ratio)).bg(rgb(TEAL))),
                    )
                })
                .when(state.expanded, |panel| {
                    panel.child(div().truncate().child(progress.path.display().to_string()))
                });
        }
        let controls =
            row.flex_wrap()
                .child(
                    chip("安全复制", !robo)
                        .id("safe-copy")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.transfer.options.engine = Engine::Safe;
                            cx.notify();
                        })),
                )
                .child(chip("Robocopy", robo).id("robocopy").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.transfer.options.engine = Engine::Robocopy;
                        this.transfer.options.verify = false;
                        cx.notify();
                    },
                )))
                .when(!robo, |s| {
                    s.child(
                        chip(
                            if state.options.verify {
                                "✓ SHA-256"
                            } else {
                                "校验 SHA-256"
                            },
                            state.options.verify,
                        )
                        .id("verify-copy")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.transfer.options.verify = !this.transfer.options.verify;
                            cx.notify();
                        })),
                    )
                })
                .child(div().flex_1())
                .child(
                    chip("收起", false)
                        .id("close-transfer")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_transfer(cx))),
                );
        let hint = if robo {
            "Ctrl+V 跳过同名文件。Robocopy 直接写入，取消后可能留下部分文件。"
        } else {
            "Ctrl+C 复制所选项，Ctrl+V 粘贴并跳过同名文件。"
        };
        panel
            .child(controls)
            .child(hint)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        chip("差异更新粘贴…", false)
                            .id("update-paste")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_paste(Existing::Update, false, window, cx)
                            })),
                    )
                    .when(robo, |row| {
                        row.child(chip("续传更新…", false).id("resume-paste").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.confirm_paste(Existing::Update, true, window, cx)
                            }),
                        ))
                    })
                    .child(
                        chip("覆盖粘贴…", false)
                            .text_color(rgb(RED))
                            .id("overwrite-paste")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_paste(Existing::Overwrite, false, window, cx)
                            })),
                    ),
            )
            .when(!state.summary.is_empty(), |s| {
                s.child(
                    div()
                        .text_color(rgb(if state.failed { RED } else { INK }))
                        .child(state.summary.clone()),
                )
            })
            .when(!state.details.is_empty(), |s| {
                s.child(
                    div()
                        .id("copy-details")
                        .max_h(px(76.))
                        .overflow_y_scroll()
                        .children(
                            state
                                .details
                                .iter()
                                .map(|detail| div().child(detail.clone())),
                        ),
                )
            })
    }
}
