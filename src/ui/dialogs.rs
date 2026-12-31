use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use super::profiles::Next;
use super::shell::Shell;
use super::theme::{GAP, Palette};
use super::update::news;
use super::widgets::{self, Look, Tone, any, button, facts, labelled, note, segments, small, tick, toggle, with_icon};
use crate::model::Mode;
use crate::workflow::{Job, Kind, import};

pub enum Dialog {
    /**
     * `risks` and `tasks` hold what the user has accepted so far.
     */
    Confirm {
        kind: Kind,
        job: Box<Job>,
        risks: bool,
        tasks: bool,
    },
    Stop,
    /**
     * Rename the profile at `index`, or name a new one when it is `None`.
     * `copy` is the profile that the new one starts from. `problem` says why a name was refused.
     */
    ProfileName {
        index: Option<usize>,
        copy: Option<usize>,
        problem: Option<String>,
    },
    DeleteProfile(usize),
    ResetProfile(usize),
    /**
     * The profile in use has unsaved changes. `Next` is done after the answer.
     */
    Unsaved(Next),
    /**
     * What a new version of the app changes.
     */
    News {
        version: String,
        notes: String,
    },
    Task {
        index: Option<usize>,
        from_file: bool,
        enabled: bool,
        stop: bool,
    },
}

/**
 * A dialog title.
 */
pub fn title(text: impl Into<SharedString>) -> AnyElement {
    any(div().text_size(px(18.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child(text.into()))
}

impl Shell {
    /**
     * The content of the open dialog, or `None` when no dialog is open.
     */
    pub fn dialog_view(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let parts = match self.dialog.as_ref()? {
            Dialog::Confirm { kind, job, risks, tasks } => {
                confirm(*kind, job, &self.profiles.current().name, *risks, *tasks, p, cx)
            }
            Dialog::Stop => self.stop_question(p, cx),
            Dialog::ProfileName { index, copy, problem } => self.profile_editor(*index, *copy, problem.clone(), p, cx),
            Dialog::DeleteProfile(index) => self.delete_question(*index, p, cx),
            Dialog::ResetProfile(index) => self.reset_question(*index, p, cx),
            Dialog::Unsaved(next) => self.unsaved_question(*next, p, cx),
            Dialog::News { version, notes } => news(version, notes, &self.news_scroll, p, cx),
            Dialog::Task { index, from_file, enabled, stop } => {
                self.task_editor(index.is_some(), *from_file, *enabled, *stop, p, cx)
            }
        };
        Some(any(div().flex().flex_col().gap(GAP).children(parts)))
    }

    /**
     * Ask before a run is stopped, and say what stopping leaves behind.
     */
    fn stop_question(&self, p: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let importing = self.run.as_ref().is_some_and(|run| run.kind == Kind::Import);
        let (name, text) = if importing {
            (
                "import",
                "Data already committed will stay in the database. The target schema may be left partly imported.",
            )
        } else {
            ("export", "The dump file will be incomplete and cannot be used. The database is not affected.")
        };
        vec![
            title(format!("Stop this {name}?")),
            any(text),
            buttons(vec![
                any(button("keep-running", "Keep running", Look::Primary, true, p, cx, |s, window, cx| {
                    s.close_dialog(window, cx);
                })),
                any(button(
                    "stop-now",
                    with_icon(widgets::STOP, "Stop now"),
                    Look::Danger,
                    true,
                    p,
                    cx,
                    |s, window, cx| {
                        s.stop_run();
                        s.close_dialog(window, cx);
                    },
                )),
            ]),
        ]
    }

    /**
     * The form that adds or edits a SQL task.
     */
    fn task_editor(
        &self,
        existing: bool,
        from_file: bool,
        enabled: bool,
        stop: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = vec![
            title(if existing { "Edit SQL task" } else { "Add SQL task" }),
            any(labelled("Task name", self.input("task.name"))),
            any(segments(
                "task-source",
                &[(false, "Inline SQL"), (true, ".sql file")],
                from_file,
                p,
                cx,
                |s, file, _| {
                    if let Some(Dialog::Task { from_file, .. }) = &mut s.dialog {
                        *from_file = file;
                    }
                },
            )),
        ];
        if from_file {
            let browse =
                button("pick-sql", with_icon(widgets::FOLDER, "Browse"), Look::Plain, true, p, cx, |_, window, cx| {
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title("Choose a SQL file")
                        .add_filter("SQL script", &["sql"])
                        .set_parent(window);
                    cx.spawn(async move |this, cx| {
                        if let Some(file) = dialog.pick_file().await {
                            let path = file.path().display().to_string();
                            this.update(cx, |shell, cx| shell.set_text("task.file", &path, cx)).ok();
                        }
                    })
                    .detach();
                });
            let path = div().flex_1().min_w_0().child(labelled("SQL file path", self.input("task.file")));
            parts.push(any(div().flex().items_end().gap(px(8.)).child(path).child(browse)));
        } else {
            parts.push(any(labelled("SQL to run", self.input("task.sql"))));
            parts.push(any(small(
                "End statements with ; and PL/SQL blocks with / on its own line. This text is saved in the settings file, so do not put passwords in it.",
                p,
            )));
        }
        parts.push(any(toggle("task-enabled", "Run this task after import", "", enabled, p, cx, |s, on, _| {
            if let Some(Dialog::Task { enabled, .. }) = &mut s.dialog {
                *enabled = on;
            }
        })));
        parts.push(any(toggle("task-stop", "Stop remaining tasks if this one fails", "", stop, p, cx, |s, on, _| {
            if let Some(Dialog::Task { stop, .. }) = &mut s.dialog {
                *stop = on;
            }
        })));
        let ready = self.drafted_task(cx).is_some();
        parts.push(buttons(vec![
            cancel(p, cx),
            any(button(
                "save-task",
                with_icon(widgets::SAVE, "Save task"),
                Look::Primary,
                ready,
                p,
                cx,
                |s, window, cx| s.save_task(window, cx),
            )),
        ]));
        parts
    }
}

/**
 * The button that closes the dialog without doing anything.
 */
pub fn cancel(p: Palette, cx: &mut Context<Shell>) -> AnyElement {
    any(button("dialog-cancel", "Cancel", Look::Plain, true, p, cx, |s, window, cx| s.close_dialog(window, cx)))
}

/**
 * The buttons at the bottom of a dialog.
 */
pub fn buttons(buttons: Vec<AnyElement>) -> AnyElement {
    any(div().flex().flex_wrap().justify_end().gap(px(8.)).children(buttons))
}

/**
 * The summary of a run, with a tick for its risks and one for its SQL tasks. Both must be set to start.
 */
fn confirm(
    kind: Kind,
    job: &Job,
    profile: &str,
    risks_ok: bool,
    tasks_ok: bool,
    p: Palette,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let settings = &job.settings;
    let risks = &job.confirmation.risks;
    let tasks = &job.confirmation.tasks;
    let mut parts = Vec::new();
    match kind {
        Kind::Import => {
            let form = &settings.import;
            let target = match form.mode {
                Mode::Full => "every schema in the dump".to_string(),
                _ => import::target(form),
            };
            let admin = if !settings.admin_uses_password {
                "Windows authentication".to_string()
            } else {
                format!("SYS password, {}", settings.admin.label())
            };
            parts.push(title(format!("Import into {target}?")));
            parts.push(any(facts(
                vec![
                    ("Profile", profile.to_string()),
                    ("Dump file", form.dump.clone()),
                    ("Target schema", target),
                    ("Database", settings.import_connection.label()),
                    ("Import user", settings.import_connection.user.clone()),
                    ("Admin sign-in", admin),
                ],
                p,
            )));
        }
        Kind::Export => {
            let form = &settings.export;
            let source = settings.export_source();
            let what = match form.mode {
                Mode::Full => "Full database".to_string(),
                Mode::Schema => format!("Schema: {}", form.owners),
                Mode::Tables => format!("Selected tables: {}", form.tables),
            };
            parts.push(title("Export this data?"));
            parts.push(any(facts(
                vec![
                    ("Profile", profile.to_string()),
                    ("Database", source.label()),
                    ("Export user", source.user.clone()),
                    ("Export", what),
                    ("Dump file", form.path.clone()),
                ],
                p,
            )));
            parts.push(any("The source database will not be changed."));
        }
    }
    if let Some(step) = job.resume.from {
        parts.push(any(format!("Retry: goes on at \"{step}\". The checks run again, the steps already done do not.")));
    }
    if !risks.is_empty() {
        parts.push(any(note(Tone::Bad, p)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("This cannot be undone"))
            .children(risks.iter().map(|risk| div().child(risk.clone())))));
        let label = "I have checked the target and accept these changes";
        parts.push(any(tick("accept-risks", label, risks_ok, p, cx, |s, on, _| {
            if let Some(Dialog::Confirm { risks, .. }) = &mut s.dialog {
                *risks = on;
            }
        })));
    }
    if !tasks.is_empty() {
        let plural = if tasks.len() > 1 { "s" } else { "" };
        let names = tasks.iter().map(|task| task.name.as_str()).collect::<Vec<_>>().join(", ");
        let label = format!("Run {} post-import SQL task{plural} as SYSDBA: {names}", tasks.len());
        parts.push(any(tick("accept-tasks", label, tasks_ok, p, cx, |s, on, _| {
            if let Some(Dialog::Confirm { tasks, .. }) = &mut s.dialog {
                *tasks = on;
            }
        })));
    }
    let ready = (risks.is_empty() || risks_ok) && (tasks.is_empty() || tasks_ok);
    let look = if risks.is_empty() { Look::Primary } else { Look::Danger };
    let label = if kind == Kind::Import { "Import now" } else { "Export now" };
    parts.push(buttons(vec![
        cancel(p, cx),
        any(button("start-run", with_icon(widgets::PLAY, label), look, ready, p, cx, |s, window, cx| {
            s.start_run(window, cx)
        })),
    ]));
    parts
}
