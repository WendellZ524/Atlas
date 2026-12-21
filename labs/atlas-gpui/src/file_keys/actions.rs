use super::{
    Browser, Decision, Engine, Existing, PendingCopy, Policy, TransferState, native_handle, paste,
};
use gpui::{Context, KeyDownEvent, Window};

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Cancel,
    Start,
    Both,
    Skip,
    Replace,
}

impl Browser {
    pub(crate) fn dismiss_transfer(&mut self) {
        self.transfer.decision = None;
        self.transfer.show_details = false;
    }

    pub(crate) fn toggle_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.copying {
            self.toggle_details(cx);
            return;
        }
        if self.transfer.decision.is_some() {
            self.dismiss_transfer();
        } else if self.ready_for_copy(cx) {
            match native_handle(window).and_then(|hwnd| paste(&self.path, hwnd)) {
                Err(error) => self.error = Some(error),
                Ok(task) => {
                    self.transfer = TransferState {
                        decision: Some(Decision::Advanced(task)),
                        ..Default::default()
                    };
                    self.notice = None;
                    window.focus(&self.focus, cx);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn has_transfer_details(&self) -> bool {
        !self.transfer.summary.is_empty() && self.transfer.decision.is_none()
    }

    pub(crate) fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.transfer.show_details = !self.transfer.show_details;
        cx.notify();
    }

    pub(super) fn can_paste_here(
        &self,
        task: &PendingCopy,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        if self.pending.is_some() || self.editor.is_some() || self.file_busy {
            return false;
        }
        if task.across {
            self.path == task.batch.paths[0].parent().unwrap()
                && self.other_pane_matches(&task.directory, cx)
        } else {
            native_handle(window).is_ok_and(|hwnd| task.still_selected(hwnd, &self.path))
        }
    }

    pub(crate) fn transfer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if mods.control && mods.shift && !mods.alt && key == "v" {
            if !event.is_held {
                self.toggle_transfer(window, cx);
            }
            return true;
        }
        if mods.control || mods.alt || mods.shift || mods.platform {
            return false;
        }
        let choice = match (&self.transfer.decision, key) {
            (Some(_), "escape") => Choice::Cancel,
            (Some(Decision::Conflicts(..)), "1") => Choice::Both,
            (Some(Decision::Conflicts(..)), "2") => Choice::Skip,
            (Some(Decision::Conflicts(..)), "3") => Choice::Replace,
            (Some(Decision::Conflicts(..)), "enter") => return true,
            (Some(_), "enter") => Choice::Start,
            (None, "escape") if self.transfer.show_details => {
                self.toggle_details(cx);
                return true;
            }
            _ => return false,
        };
        if !event.is_held {
            self.choose_copy(choice, window, cx);
        }
        true
    }

    pub(super) fn choose_copy(
        &mut self,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.transfer.decision.take() else {
            return;
        };
        cx.notify();
        if matches!(choice, Choice::Cancel) {
            self.notice = Some("已取消复制".into());
            return;
        }
        let task = match &prompt {
            Decision::Advanced(task)
            | Decision::Conflicts(task, _)
            | Decision::Confirm(task, _) => task,
        };
        if !self.can_paste_here(task, window, cx) {
            self.error = Some("剪贴板或目标已改变，未写入文件。请重新粘贴。".into());
            return;
        }
        if !self.ready_for_copy(cx) {
            return;
        }
        let options = self.transfer.options.clone();
        let (task, policy) = match (prompt, choice) {
            (Decision::Advanced(task), Choice::Start) => {
                if options.existing != Existing::Skip {
                    self.transfer.decision = Some(Decision::Confirm(task, None));
                    return;
                }
                let policy = if self.transfer.ask && options.engine == Engine::Safe {
                    Policy::Ask
                } else {
                    Policy::Advanced
                };
                (task, policy)
            }
            (Decision::Conflicts(task, _), Choice::Both) => (task, Policy::KeepBoth),
            (Decision::Conflicts(task, conflicts), Choice::Skip) => (task, Policy::Skip(conflicts)),
            (Decision::Conflicts(task, conflicts), Choice::Replace) => {
                if conflicts.iter().all(|c| c.compatible(&task)) {
                    self.transfer.decision = Some(Decision::Confirm(task, Some(conflicts)));
                } else {
                    self.transfer.decision = Some(Decision::Conflicts(task, conflicts));
                }
                return;
            }
            (Decision::Confirm(task, list), Choice::Start) => {
                (task, list.map_or(Policy::Advanced, Policy::Replace))
            }
            (prompt, _) => {
                self.transfer.decision = Some(prompt);
                return;
            }
        };
        self.start_copy(task, options, policy, window, cx);
    }
}
