use std::path::Path;

use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use super::shell::{Shell, advanced_button, heading, save_button};
use super::theme::{GAP, Palette};
use super::widgets::{
    self, Look, Tone, any, button, card, facts, group, note, progress, segments, select, small, toggle, with_icon,
};
use crate::model::{Mode, Statistics};
use crate::workflow::export::{size_text, suggested_path};
use crate::workflow::{Kind, LOW_SPACE};

const STATISTICS: [Statistics; 3] = [Statistics::None, Statistics::Estimate, Statistics::Compute];

impl Shell {
    /**
     * The Export screen.
     */
    pub fn export_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.settings.export;
        let modes = [(Mode::Full, "Full database"), (Mode::Schema, "Schema"), (Mode::Tables, "Selected tables")];
        let what = match form.mode {
            Mode::Full => any(small("A full export needs an export user with the EXP_FULL_DATABASE role.", p)),
            Mode::Schema => self.field("ex.owners"),
            Mode::Tables => self.field("ex.tables"),
        };
        let ready = !form.path.trim().is_empty();
        let first = card(p)
            .child(segments("ex-mode", &modes, form.mode, p, cx, |s, mode, cx| {
                s.settings.export.mode = mode;
                s.suggest_name(cx);
            }))
            .child(what)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.field("ex.path")))
                    .child(button(
                        "pick-output",
                        with_icon(widgets::FOLDER, "Browse"),
                        Look::Plain,
                        true,
                        p,
                        cx,
                        Self::pick_output,
                    )),
            )
            .children(self.space_bar(p))
            .children(self.problem_note(Kind::Export, p))
            .child(
                div().flex().child(
                    button(
                        "run-export",
                        with_icon(widgets::PLAY, "Execute export"),
                        Look::Primary,
                        ready,
                        p,
                        cx,
                        |shell, window, cx| {
                            shell.request_run(Kind::Export, window, cx);
                        },
                    )
                    .min_w(px(140.)),
                ),
            );
        let mut cards = vec![any(first)];
        if self.advanced_export {
            cards.push(self.export_options(p, window, cx));
        }
        let source = self.settings.export_source();
        let set = |text: &str| if text.trim().is_empty() { "Not set".to_string() } else { text.trim().to_string() };
        let name = Path::new(&form.path).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let rows = vec![
            ("Database", set(&source.database)),
            ("Host", if source.host.is_empty() { set("") } else { format!("{}:{}", source.host, source.port) }),
            ("Export user", set(&source.user)),
            ("Dump file", set(&name)),
        ];
        let side = card(p)
            .child(group("Before you run", true))
            .child(facts(rows, p))
            .child(self.plan_list(Kind::Export, p))
            .child(note(Tone::Warn, p).child("The dump file is not encrypted and may hold sensitive data."));
        let switch =
            advanced_button("advanced-export", self.advanced_export, p, cx, |s| s.advanced_export = !s.advanced_export);
        let save = save_button(p, cx, |saved, now| saved.export = now.export.clone());
        self.page(heading("Export to a dump file", None, vec![save, switch], p), cards, Some(any(side)), p, window)
    }

    /**
     * How full the chosen drive is, or `None` while that is not known.
     */
    fn space_bar(&self, p: Palette) -> Option<AnyElement> {
        let (folder, free, total) = self.space.as_ref()?;
        let low = *free < LOW_SPACE;
        let used = 1. - *free as f32 / (*total).max(1) as f32;
        let drive = folder.display().to_string().chars().take(2).collect::<String>();
        let text = format!("{} free of {} on drive {drive}", size_text(*free), size_text(*total));
        let text = if low { format!("Low disk space: {text}") } else { text };
        Some(any(div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(progress(used, if low { p.bad } else { p.accent }, p))
            .child(small(text, p).when(low, |this| this.text_color(p.bad)))))
    }

    /**
     * Choose the dump file with the Windows save dialog.
     */
    fn pick_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = Path::new(&self.settings.export.path);
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("Save dump file as")
            .add_filter("Oracle dump", &["dmp"])
            .set_file_name(path.file_name().unwrap_or_default().to_string_lossy())
            .set_parent(window);
        if let Some(folder) = path.parent().filter(|folder| folder.is_dir()) {
            dialog = dialog.set_directory(folder);
        }
        cx.spawn(async move |this, cx| {
            if let Some(file) = dialog.save_file().await {
                this.update(cx, |shell, cx| {
                    let path = file.path();
                    shell.settings.export.path = path.display().to_string();
                    shell.settings.export.folder =
                        path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
                    shell.problem = None;
                    shell.fill_fields(cx);
                    shell.check_space(cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /**
     * The advanced export options.
     */
    fn export_options(&self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let form = &self.settings.export;
        let left = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(toggle(
                "ex-rows",
                "Table rows",
                "Turn off to export structure only",
                form.rows,
                p,
                cx,
                |s, on, _| {
                    s.settings.export.rows = on;
                },
            ))
            .child(toggle("ex-indexes", "Indexes", "", form.indexes, p, cx, |s, on, _| s.settings.export.indexes = on))
            .child(toggle("ex-constraints", "Constraints", "", form.constraints, p, cx, |s, on, _| {
                s.settings.export.constraints = on;
            }));
        let right = div()
            .flex()
            .flex_col()
            .gap(GAP)
            .child(toggle("ex-grants", "Grants", "", form.grants, p, cx, |s, on, _| s.settings.export.grants = on))
            .child(toggle("ex-triggers", "Triggers", "", form.triggers, p, cx, |s, on, _| {
                s.settings.export.triggers = on
            }));
        let current = STATISTICS.iter().position(|value| *value == form.statistics).unwrap_or(0);
        let statistics = select(
            "ex-statistics",
            "Optimizer statistics (STATISTICS)",
            ["NONE", "ESTIMATE", "COMPUTE"],
            current,
            self.menu == Some("ex-statistics"),
            p,
            cx,
            |s, index, _| s.settings.export.statistics = STATISTICS[index],
        );
        let more = ["ex.buffer", "ex.feedback", "ex.size", "ex.query", "ex.log", "ex.extra"].map(|key| self.field(key));
        let example = Path::new(&suggested_path(form)).file_name().unwrap_or_default().to_string_lossy().into_owned();
        any(card(p)
            .child(group("Export file options", true))
            .child(self.field("ex.prefix"))
            .child(small(format!("Suggested name: {example}"), p))
            .child(group("Include", false))
            .child(
                div().flex().flex_wrap().gap(GAP).children([left, right].map(|column| column.flex_1().min_w(px(240.)))),
            )
            .child(group("Export options", false))
            .child(toggle(
                "ex-consistent",
                "Consistent snapshot (CONSISTENT)",
                "All tables from the same point in time",
                form.consistent,
                p,
                cx,
                |s, on, _| s.settings.export.consistent = on,
            ))
            .child(toggle(
                "ex-compress",
                "Merge table extents (COMPRESS)",
                "Applies when the dump is imported; does not shrink the file",
                form.compress,
                p,
                cx,
                |s, on, _| s.settings.export.compress = on,
            ))
            .child(statistics)
            .child(group("More settings", false))
            .child(self.grid(more.into(), true, window))
            .child(toggle("ex-direct", "Direct path export (DIRECT)", "", form.direct, p, cx, |s, on, _| {
                s.settings.export.direct = on;
            })))
    }
}
