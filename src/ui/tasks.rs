use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};

use super::dialogs::Dialog;
use super::shell::{Shell, heading};
use super::theme::{GAP, Palette};
use super::widgets::{self, Look, Tone, any, button, card, icon_button, small, tag, with_icon};
use crate::model::{SqlSource, SqlTask};

impl Shell {
    /**
     * The Post script screen with the list of SQL tasks.
     */
    pub fn tasks_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut body = card(p);
        let count = self.settings.tasks.len();
        if count == 0 {
            body = body.child("No SQL tasks yet. Add one to run it after each import.");
        }
        for (index, task) in self.settings.tasks.iter().enumerate() {
            let source = match &task.source {
                SqlSource::Inline(_) => "Inline SQL".to_string(),
                SqlSource::File(path) => path.display().to_string(),
            };
            let after = if task.stop_on_failure { "Stops" } else { "Continues" };
            let (state, tone, flip) =
                if task.enabled { ("Enabled", Tone::Good, "Disable") } else { ("Disabled", Tone::Info, "Enable") };
            let mut action =
                |name: &str, label, shape, ink, enabled, act: fn(&mut Shell, usize, &mut Context<Shell>)| {
                    icon_button(format!("task-{name}-{index}"), label, shape, ink, enabled, p, cx, move |s, _, cx| {
                        act(s, index, cx);
                        s.save_part(|saved, now| saved.tasks = now.tasks.clone(), cx);
                        cx.notify();
                    })
                };
            let buttons = [
                action("up", "Move up", widgets::UP, p.ink, index > 0, |s, i, _| s.settings.tasks.swap(i, i - 1)),
                action("down", "Move down", widgets::DOWN, p.ink, index + 1 < count, |s, i, _| {
                    s.settings.tasks.swap(i, i + 1)
                }),
                action("flip", flip, widgets::POWER, p.ink, true, |s, i, _| {
                    s.settings.tasks[i].enabled = !s.settings.tasks[i].enabled
                }),
            ];
            let delete = action("delete", "Delete", widgets::TRASH, p.bad, true, |s, i, cx| {
                let task = s.settings.tasks.remove(i);
                s.say(format!("{} deleted.", task.name), cx);
            });
            let edit = icon_button(
                format!("task-edit-{index}"),
                "Edit",
                widgets::PENCIL,
                p.ink,
                true,
                p,
                cx,
                move |s, window, cx| {
                    s.edit_task(Some(index), window, cx);
                },
            );
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(GAP)
                    .when(index > 0, |this| this.border_t_1().border_color(p.line).pt(px(8.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                "{}. {}",
                                index + 1,
                                task.name
                            )))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .child(tag(state, tone, p).debug_selector(move || format!("task-state-{index}")))
                                    .child(small(format!("{source}. {after} on failure."), p).flex_1().min_w_0()),
                            ),
                    )
                    .child(div().flex().flex_none().gap(px(4.)).children(buttons).child(edit).child(delete)),
            );
        }
        let add = any(button(
            "add-task",
            with_icon(widgets::PLUS, "Add SQL task"),
            Look::Primary,
            true,
            p,
            cx,
            |s, window, cx| {
                s.edit_task(None, window, cx);
            },
        ));
        let detail = "Runs in this order as SYSDBA, in the target schema, after a successful import.".to_string();
        self.page(heading("Post-import script", Some(detail), vec![add], p), vec![any(body)], None, p, window)
    }

    /**
     * Open the task dialog for an existing task, or for a new one.
     */
    fn edit_task(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let task = index.and_then(|index| self.settings.tasks.get(index).cloned()).unwrap_or(SqlTask {
            name: String::new(),
            source: SqlSource::Inline(String::new()),
            enabled: true,
            stop_on_failure: true,
        });
        let (sql, file) = match &task.source {
            SqlSource::Inline(sql) => (sql.clone(), String::new()),
            SqlSource::File(path) => (String::new(), path.display().to_string()),
        };
        self.set_text("task.name", &task.name, cx);
        self.set_text("task.sql", &sql, cx);
        self.set_text("task.file", &file, cx);
        let from_file = matches!(task.source, SqlSource::File(_));
        let dialog = Dialog::Task { index, from_file, enabled: task.enabled, stop: task.stop_on_failure };
        self.open_dialog(dialog, window, cx);
        self.focus_field("task.name", window, cx);
    }

    /**
     * The task in the open dialog, or `None` while something is missing.
     */
    pub fn drafted_task(&self, cx: &Context<Self>) -> Option<SqlTask> {
        let Some(Dialog::Task { from_file, enabled, stop, .. }) = &self.dialog else { return None };
        let name = self.text("task.name", cx).trim().to_string();
        let text = self.text(if *from_file { "task.file" } else { "task.sql" }, cx);
        if name.is_empty() || text.trim().is_empty() {
            return None;
        }
        let source = if *from_file { SqlSource::File(text.trim().into()) } else { SqlSource::Inline(text) };
        Some(SqlTask { name, source, enabled: *enabled, stop_on_failure: *stop })
    }

    /**
     * Keep the task from the dialog and save the list.
     */
    pub fn save_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.drafted_task(cx) else { return };
        let Some(Dialog::Task { index, .. }) = self.dialog else { return };
        match index.and_then(|index| self.settings.tasks.get_mut(index)) {
            Some(old) => *old = task,
            None => self.settings.tasks.push(task),
        }
        self.close_dialog(window, cx);
        if self.save_part(|saved, now| saved.tasks = now.tasks.clone(), cx) {
            self.say("Task saved.", cx);
        }
    }
}
