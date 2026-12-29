use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};

use super::shell::{Shell, advanced_button, heading, save_button};
use super::theme::{CONTROL, GAP, Palette, RADIUS};
use super::widgets::{
    self, Look, Tone, any, button, card, facts, group, icon, labelled, segments, small, tag, toggle, with_icon,
};
use crate::model::{Mode, Strategy};
use crate::workflow::export::size_text;
use crate::workflow::{Kind, import};

impl Shell {
    /**
     * The Import screen.
     */
    pub fn import_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.settings.import;
        let ready = !form.dump.is_empty();
        let target = import::target(form);
        let target = match form.mode {
            Mode::Full => "Every schema in the dump".to_string(),
            _ if target.is_empty() => "Not set".to_string(),
            _ => target,
        };
        let connection = &self.settings.import_connection;
        let user = if connection.user.is_empty() { "Not set".into() } else { connection.user.clone() };
        let rows = vec![("Target schema", target), ("Database", connection.label()), ("Import user", user)];
        let first = card(p)
            .child(group("Dump file", true))
            .child(self.dump_box(p, cx))
            .child(small("Data Pump files made with expdp are not supported.", p))
            .children(self.problem_note(Kind::Import, p))
            .child(
                div().flex().child(
                    button(
                        "run-import",
                        with_icon(widgets::PLAY, "Execute import"),
                        Look::Primary,
                        ready,
                        p,
                        cx,
                        |shell, window, cx| {
                            shell.request_run(Kind::Import, window, cx);
                        },
                    )
                    .min_w(px(140.)),
                ),
            );
        let mut cards = vec![any(first)];
        if self.advanced_import {
            cards.push(self.import_options(p, window, cx));
        }
        let side =
            card(p).child(group("Before you run", true)).child(facts(rows, p)).child(self.plan_list(Kind::Import, p));
        let switch =
            advanced_button("advanced-import", self.advanced_import, p, cx, |s| s.advanced_import = !s.advanced_import);
        let save = save_button(p, cx, |saved, now| saved.import = now.import.clone());
        self.page(heading("Import a dump file", None, vec![save, switch], p), cards, Some(any(side)), p, window)
    }

    /**
     * The box that takes a dump file by drop or Browse and shows what is known of it.
     */
    fn dump_box(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let dump = &self.settings.import.dump;
        let empty = dump.is_empty();
        let name = dump.rsplit('\\').next().unwrap_or_default().to_string();
        let (title, detail, mark) = match &self.dump {
            _ if empty => ("Choose a .dmp file".to_string(), "Classic exp.exe dumps only".to_string(), None),
            None => (name, "Checking the file".into(), None),
            Some(Err(error)) => (name, error.clone(), Some(tag("Cannot be used", Tone::Bad, p))),
            Some(Ok(info)) => {
                let mut detail = size_text(info.size);
                if let Some(time) = info.modified {
                    let time = chrono::DateTime::<chrono::Local>::from(time);
                    detail += &format!(", modified {}", time.format("%d %b %Y %H:%M"));
                }
                let mark = match &info.version {
                    Some(version) => {
                        detail += &format!(", made by exp.exe {version}");
                        tag("Valid file", Tone::Good, p)
                    }
                    None => tag("Unknown format", Tone::Warn, p),
                };
                (name, detail, Some(mark))
            }
        };
        let (label, look) = if empty { ("Browse", Look::Primary) } else { ("Change file", Look::Plain) };
        any(div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(GAP)
            .px(GAP)
            .py(px(10.))
            .border_1()
            .border_dashed()
            .border_color(p.accent)
            .rounded(RADIUS)
            .bg(p.soft)
            .child(icon(widgets::DATABASE, 28.).text_color(p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(small(detail, p)),
            )
            .children(mark)
            .child(button("pick-dump", with_icon(widgets::FOLDER, label), look, true, p, cx, |_, window, cx| {
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Choose a dump file")
                    .add_filter("Oracle dump", &["dmp"])
                    .set_parent(window);
                cx.spawn(async move |this, cx| {
                    if let Some(file) = dialog.pick_file().await {
                        this.update(cx, |shell, cx| shell.set_dump(file.path(), cx)).ok();
                    }
                })
                .detach();
            })))
    }

    /**
     * Choose what happens to the target user, and set the options that go with it.
     */
    fn set_strategy(&mut self, strategy: Strategy) {
        let form = &mut self.settings.import;
        form.strategy = strategy;
        form.kill_sessions = strategy.drops();
        form.grant_roles = strategy.creates();
        form.grant_dba = false;
    }

    /**
     * The advanced import options.
     */
    fn import_options(&self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.settings.import;
        let modes = [(Mode::Full, "Full"), (Mode::Schema, "Schema"), (Mode::Tables, "Selected tables")];
        let mut body = card(p)
            .child(group("What to import", true))
            .child(segments("im-mode", &modes, form.mode, p, cx, |s, mode, _| s.settings.import.mode = mode))
            .when(form.mode == Mode::Tables, |this| this.child(self.field("im.tables")));
        if form.mode == Mode::Full {
            body = body.child(small(
                "A full import writes to every schema in the dump file. It needs an import user with the IMP_FULL_DATABASE role.",
                p,
            ));
        } else {
            body = body.child(group("Target schema", false)).children(self.target_options(p, window, cx));
        }
        any(body
            .child(group("Import options", false))
            .child(toggle(
                "im-ignore",
                "Continue if objects already exist (IGNORE)",
                "Rows are added to tables that already exist",
                form.ignore,
                p,
                cx,
                |s, on, _| s.settings.import.ignore = on,
            ))
            .child(toggle(
                "im-destroy",
                "Reuse existing data files (DESTROY)",
                "May overwrite data in existing tablespace files",
                form.destroy,
                p,
                cx,
                |s, on, _| s.settings.import.destroy = on,
            ))
            .child(group("More settings", false))
            .child(self.grid(
                ["im.buffer", "im.feedback", "im.log", "im.extra"].map(|key| self.field(key)).into(),
                true,
                window,
            ))
            .child(toggle(
                "im-commit",
                "Commit after each batch of rows (COMMIT)",
                "",
                form.commit,
                p,
                cx,
                |s, on, _| {
                    s.settings.import.commit = on;
                },
            ))
            .child(toggle(
                "im-show",
                "Only list the dump contents, import nothing (SHOW)",
                "",
                form.show,
                p,
                cx,
                |s, on, _| s.settings.import.show = on,
            ))
            .child(toggle(
                "im-compile",
                "Compile procedures and packages (COMPILE)",
                "",
                form.compile,
                p,
                cx,
                |s, on, _| {
                    s.settings.import.compile = on;
                },
            )))
    }

    /**
     * The options for the target schema. With the same schema, the target follows the dump and is read-only.
     */
    fn target_options(&self, p: Palette, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let form = &self.settings.import;
        let strategies = [
            (Strategy::SameExisting, "Same existing user"),
            (Strategy::AnotherExisting, "Another existing user"),
            (Strategy::CreateNew, "Create new user"),
            (Strategy::DropRecreate, "Drop and recreate"),
        ];
        let target = if form.strategy == Strategy::SameExisting {
            any(labelled(
                "Import into schema (TOUSER)",
                div()
                    .h(CONTROL)
                    .px(px(11.))
                    .flex()
                    .items_center()
                    .rounded(RADIUS)
                    .bg(p.track)
                    .text_color(p.mute)
                    .child(import::target(form)),
            ))
        } else {
            self.field("im.to")
        };
        let left = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(toggle(
                "im-kill",
                "Disconnect target user sessions",
                "Ends every open session of this user",
                form.kill_sessions,
                p,
                cx,
                |s, on, _| s.settings.import.kill_sessions = on,
            ))
            .child(toggle(
                "im-drop",
                "Drop target user (CASCADE)",
                "Permanently deletes the user and all its objects",
                form.strategy.drops(),
                p,
                cx,
                |s, on, _| s.settings.import.strategy = if on { Strategy::DropRecreate } else { Strategy::CreateNew },
            ))
            .child(toggle("im-create", "Create target user", "", form.strategy.creates(), p, cx, |s, on, _| {
                s.settings.import.strategy = if on { Strategy::CreateNew } else { Strategy::AnotherExisting };
            }));
        let right = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(toggle("im-grant", "Grant roles to target user", "", form.grant_roles, p, cx, |s, on, _| {
                s.settings.import.grant_roles = on;
            }))
            .when(form.grant_roles, |this| this.child(self.field("im.roles")))
            .child(toggle(
                "im-dba",
                "Grant DBA role to target user",
                "Gives full database control",
                form.grant_dba,
                p,
                cx,
                |s, on, _| s.settings.import.grant_dba = on,
            ));
        let mut items = vec![
            any(segments("im-target", &strategies, form.strategy, p, cx, |s, strategy, _| s.set_strategy(strategy))),
            self.grid(vec![self.field("im.from"), target], true, window),
            any(div()
                .flex()
                .flex_wrap()
                .gap(GAP)
                .children([left, right].map(|column| column.flex_1().min_w(px(240.))))),
        ];
        if form.strategy.creates() {
            items.push(any(group("New user", false).text_size(px(13.))));
            items.push(self.grid(
                ["pw.new", "im.ts", "im.temp", "im.quota"].map(|key| self.field(key)).into(),
                true,
                window,
            ));
        }
        items
    }
}
