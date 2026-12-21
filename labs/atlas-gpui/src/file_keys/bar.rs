use super::{Browser, Decision, Engine, Existing, PendingCopy, Progress, Running, actions::Choice};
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

fn row() -> Div {
    div().flex().w_full().min_w_0().items_center().gap(px(6.))
}

fn line(text: String) -> Div {
    div().min_w_0().truncate().child(text)
}

fn button(text: &'static str, choice: Choice, cx: &mut Context<Browser>) -> Stateful<Div> {
    chip(text, matches!(choice, Choice::Both | Choice::Start))
        .id(text)
        .aria_label(text)
        .on_click(cx.listener(move |this, _, window, cx| this.choose_copy(choice, window, cx)))
}

fn describe(progress: &Progress, engine: Engine, seconds: f64) -> String {
    if progress.phase.is_empty() {
        return "正在检查所选项目…".to_owned();
    }
    if engine == Engine::Robocopy {
        return format!(
            "Robocopy {}  ·  {}/{} 批",
            progress.phase, progress.completed_batches, progress.total_batches
        );
    }
    if progress.phase == "枚举中" {
        return format!("枚举中  ·  已发现 {}", bytes(progress.total_bytes));
    }
    let mut text = format!(
        "{}  ·  {} / {}  ·  已完成 {} 个文件",
        progress.phase,
        bytes(progress.accounted_bytes),
        bytes(progress.total_bytes),
        progress.files
    );
    if progress.phase == "复制中" && seconds >= 1. && progress.bytes > 0 {
        let rate = progress.bytes as f64 / seconds;
        let remaining = progress
            .total_bytes
            .saturating_sub(progress.accounted_bytes);
        text.push_str(&format!("  ·  {}/s", bytes(rate as u64)));
        if remaining > 0 {
            text.push_str(&format!(
                "  ·  约 {:.0} 秒",
                (remaining as f64 / rate).ceil()
            ));
        }
    }
    text
}

fn path_line(id: &'static str, text: String) -> Stateful<Div> {
    line(text.clone())
        .id(id)
        .tooltip(move |_, cx| cx.new(|_| crate::view::Hint(text.clone().into())).into())
}

fn description(task: &PendingCopy, first_index: usize) -> Div {
    let paths = &task.batch.paths;
    let first = &paths[first_index];
    let path = first.display();
    let target = task.directory.display();
    let text = if paths.len() == 1 {
        format!("来源   {path}")
    } else {
        format!("来源   {path} 等 {} 项", paths.len())
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(path_line("paste-source", text))
        .child(path_line("paste-target", format!("目标   {target}")))
}

impl Browser {
    pub(crate) fn transfer_probe(&self) -> String {
        let state = &self.transfer;
        if self.dock.is_some() && state.decision.is_none() && !self.copying {
            return String::new();
        }
        let mode = match &state.decision {
            Some(Decision::Advanced(_)) => "advanced",
            Some(Decision::Conflicts(..)) => "conflict",
            Some(Decision::Confirm(..)) => "replace",
            None if self.copying => "running",
            None => "idle",
        };
        format!(
            " | transfer={:?} verify={} copying={} failed={} mode={mode}",
            state.options.engine, state.options.verify, self.copying, state.failed
        )
    }

    fn advanced_copy(&self, panel: Div, task: &PendingCopy, cx: &mut Context<Self>) -> Div {
        let opts = &self.transfer.options;
        let robo = opts.engine == Engine::Robocopy;
        let mut controls = row()
            .flex_wrap()
            .child(
                chip("安全复制", !robo)
                    .id("safe-copy")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.transfer.options.engine = Engine::Safe;
                        this.transfer.options.restartable = false;
                        cx.notify();
                    })),
            )
            .child(chip("Robocopy", robo).id("robocopy").on_click(cx.listener(
                |this, _, _, cx| {
                    this.transfer.options.engine = Engine::Robocopy;
                    this.transfer.options.verify = false;
                    this.transfer.ask = false;
                    cx.notify();
                },
            )));
        if !robo {
            controls = controls.child(
                chip(
                    if opts.verify {
                        "✓ SHA-256"
                    } else {
                        "校验 SHA-256"
                    },
                    opts.verify,
                )
                .id("verify-copy")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transfer.options.verify = !this.transfer.options.verify;
                    cx.notify();
                })),
            );
        }
        controls = controls
            .child(div().flex_1())
            .child(button("取消", Choice::Cancel, cx))
            .child(button("开始复制", Choice::Start, cx));
        let mut policies = row().flex_wrap().child("同名处理");
        for (text, existing, ask) in [
            ("询问", Existing::Skip, true),
            ("跳过", Existing::Skip, false),
            ("替换…", Existing::Overwrite, false),
            ("差异更新…", Existing::Update, false),
        ] {
            if ask && robo {
                continue;
            }
            policies = policies.child(
                chip(text, self.transfer.ask == ask && opts.existing == existing)
                    .id(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.transfer.ask = ask;
                        this.transfer.options.existing = existing;
                        this.transfer.options.restartable = false;
                        cx.notify();
                    })),
            );
        }
        if robo && opts.existing == Existing::Update {
            policies = policies.child(
                chip(
                    if opts.restartable {
                        "✓ 续传"
                    } else {
                        "续传"
                    },
                    opts.restartable,
                )
                .id("resume-paste")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.transfer.options.restartable = !this.transfer.options.restartable;
                    cx.notify();
                })),
            );
        }
        panel
            .child(controls)
            .child(policies)
            .child(description(task, 0))
            .when(robo, |s| {
                s.child("Robocopy 直接写入，取消后可能留下不完整文件。")
            })
    }

    fn copy_progress(&self, panel: Div, running: &Running, cx: &mut Context<Self>) -> Div {
        let elapsed = running.started.elapsed().as_secs_f64();
        if elapsed < 0.2 && !self.transfer.show_details {
            return div();
        }
        let progress = running.progress.lock().unwrap();
        let stopping = running.stop.load(Ordering::Relaxed);
        let engine = self.transfer.options.engine;
        let details = self.transfer.show_details;
        let (done, total) = if engine == Engine::Robocopy {
            (progress.completed_batches, progress.total_batches)
        } else {
            (progress.accounted_bytes, progress.total_bytes)
        };
        panel
            .child(
                row()
                    .child(
                        line(describe(&progress, engine, elapsed))
                            .flex_1()
                            .text_color(rgb(INK)),
                    )
                    .child(
                        chip(if details { "收起" } else { "详情" }, false)
                            .id("progress-details")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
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
                            if let Some(running) = &this.transfer.running {
                                running.stop.store(true, Ordering::Relaxed);
                                cx.notify();
                            }
                        })),
                    ),
            )
            .when(total > 0 && progress.phase != "枚举中", |s| {
                let ratio = (done as f64 / total as f64).min(1.) as f32;
                s.child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .bg(rgb(0xd6e2e3))
                        .child(div().h_full().w(relative(ratio)).bg(rgb(TEAL))),
                )
            })
            .when(details, |s| {
                s.child(line(progress.path.display().to_string()))
            })
    }

    pub(crate) fn transfer_bar(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.transfer;
        if state.running.is_none() && state.decision.is_none() && !state.show_details {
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
            .gap(px(6.))
            .mb(px(5.));
        if let Some(running) = &state.running {
            return self.copy_progress(panel, running, cx);
        }
        match &state.decision {
            Some(Decision::Advanced(task)) => self.advanced_copy(panel, task, cx),
            Some(Decision::Conflicts(task, conflicts)) => {
                let first = &task.batch.paths[conflicts[0].index];
                let name = first.file_name().unwrap().to_string_lossy();
                let count = conflicts.len();
                let compatible = conflicts.iter().all(|item| item.compatible(task));
                let title = if count == 1 {
                    format!("目标中已有「{name}」")
                } else {
                    format!("目标中已有「{name}」等 {count} 个同名项")
                };
                panel
                    .child(
                        line(title)
                            .text_color(rgb(INK))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(path_line(
                        "conflict-target",
                        format!("对全部同名项生效   ·   目标  {}", task.directory.display()),
                    ))
                    .when(!compatible, |s| s.child("文件与文件夹同名，不能直接替换。"))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button("1  保留两者", Choice::Both, cx))
                            .child(button("2  跳过同名项", Choice::Skip, cx))
                            .when(compatible, |r| {
                                r.child(
                                    button("3  替换…", Choice::Replace, cx).text_color(rgb(RED)),
                                )
                            })
                            .child(div().flex_1())
                            .child(button("取消", Choice::Cancel, cx)),
                    )
            }
            Some(Decision::Confirm(task, conflicts)) => {
                let update = state.options.existing == Existing::Update;
                let count = conflicts.as_ref().map_or(task.batch.paths.len(), Vec::len);
                let title = if update {
                    format!(
                        "确认差异更新这 {count} 项？大小或修改时间不同就替换，包括更新的目标文件。"
                    )
                } else {
                    format!(
                        "确认替换这 {count} 项中的同名文件？同名文件夹将合并，内部同名文件也会被替换。"
                    )
                };
                panel
                    .child(div().text_color(rgb(RED)).child(title))
                    .child(description(
                        task,
                        conflicts.as_ref().map_or(0, |items| items[0].index),
                    ))
                    .child(
                        row()
                            .flex_wrap()
                            .child(if state.options.engine == Engine::Robocopy {
                                "Robocopy 中断后可能留下不完整文件。"
                            } else {
                                "已替换的文件无法撤销。"
                            })
                            .child(div().flex_1())
                            .child(button("取消", Choice::Cancel, cx))
                            .child(
                                button(
                                    if update {
                                        "确认更新"
                                    } else {
                                        "确认替换"
                                    },
                                    Choice::Start,
                                    cx,
                                )
                                .bg(rgb(RED))
                                .hover(|s| s.bg(rgb(0x90291e))),
                            ),
                    )
            }
            None => panel
                .child(
                    row()
                        .child(
                            line(state.summary.clone())
                                .flex_1()
                                .text_color(rgb(if state.failed { RED } else { INK })),
                        )
                        .child(
                            chip("收起", false)
                                .id("close-transfer")
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
                        ),
                )
                .when(!state.details.is_empty(), |s| {
                    s.child(
                        div()
                            .id("copy-details")
                            .max_h(px(96.))
                            .overflow_y_scroll()
                            .children(state.details.iter().map(|note| div().child(note.clone()))),
                    )
                }),
        }
    }
}
