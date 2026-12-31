use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px};

use super::shell::{Check, Shell, heading};
use super::theme::{GAP, Palette};
use super::widgets::{
    self, Look, Tone, any, button, card, group, note, segments, select, small, tag, toggle, with_icon,
};
use crate::model::{Connection, Settings};
use crate::oracle::{self, Tool};
use crate::workflow;

const TOOLS: [Tool; 3] = [Tool::Imp, Tool::Exp, Tool::SqlPlus];
const BY: &[&str] = &["Service Name", "SID"];

/**
 * Controls of one account. The position matches `PASSWORDS`.
 */
struct Account {
    title: &'static str,
    detail: &'static str,
    test: &'static str,
    by: &'static str,
    net: [&'static str; 3],
    connection: fn(&mut Shell) -> &mut Connection,
}

const ACCOUNTS: [Account; 3] = [
    Account {
        title: "Admin (SYSDBA)",
        detail: "For user setup, checks and post-import SQL",
        test: "test-admin",
        by: "by-admin",
        net: ["admin.host", "admin.port", "admin.db"],
        connection: |s| &mut s.settings.admin,
    },
    Account {
        title: "Import user",
        detail: "Runs imp.exe on the target database",
        test: "test-import",
        by: "by-import",
        net: ["import.host", "import.port", "import.db"],
        connection: |s| &mut s.settings.import_connection,
    },
    Account {
        title: "Export user",
        detail: "Runs exp.exe on the source database",
        test: "test-export",
        by: "by-export",
        net: ["export.host", "export.port", "export.db"],
        connection: |s| &mut s.settings.export_connection,
    },
];

impl Shell {
    /**
     * The Connections screen: tools, admin, import and export accounts.
     */
    pub fn connections_page(&mut self, p: Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut cards = vec![self.tools_card(p, cx)];
        let uses_password = self.settings.admin_uses_password;
        let ways = [(false, "Windows authentication"), (true, "SYS password")];
        let mut admin = vec![any(segments("admin-way", &ways, uses_password, p, cx, |s, way, _| {
            s.settings.admin_uses_password = way;
            s.tests[0] = Check::None;
        }))];
        if uses_password {
            admin.push(self.account_fields(0, vec![self.field("pw.admin")], p, window, cx));
        } else {
            admin.push(any(small("Uses your Windows account. Works only on the database server itself.", p)));
        }
        cards.push(self.account_card(0, admin, p, cx));

        let import = vec![self.field("import.user"), self.field("pw.import")];
        let import = vec![self.account_fields(1, import, p, window, cx)];
        cards.push(self.account_card(1, import, p, cx));

        let shared = self.settings.export_uses_import_connection;
        let mut export = vec![any(toggle(
            "share-connection",
            "Use the import connection for export too",
            "",
            shared,
            p,
            cx,
            |s, on, _| {
                s.settings.export_uses_import_connection = on;
                s.tests[2] = Check::None;
            },
        ))];
        if !shared {
            let fields = vec![self.field("export.user"), self.field("pw.export")];
            export.push(self.account_fields(2, fields, p, window, cx));
        }
        cards.push(self.account_card(2, export, p, cx));
        cards.push(self.version_card(p, cx));

        let save = any(button(
            "save-connections",
            with_icon(widgets::SAVE, "Save connections"),
            Look::Primary,
            true,
            p,
            cx,
            |s, _, cx| {
                s.save_connections(cx);
            },
        ));
        self.page(heading("Connections", None, vec![save], p), cards, None, p, window)
    }

    /**
     * The card that shows where each Oracle tool was found, with buttons to change it.
     */
    fn tools_card(&self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut body = card(p).child(group("Oracle tools", true));
        for (index, tool) in TOOLS.into_iter().enumerate() {
            let (mark, detail) = match &self.tools[index] {
                Check::Good(text) => {
                    let (version, path) = text.split_once('\n').unwrap_or((text, ""));
                    (Some(tag(version.to_string(), Tone::Good, p)), path.to_string())
                }
                Check::Bad(error) => (Some(tag("Not found", Tone::Bad, p)), error.clone()),
                _ => (None, "Checking".to_string()),
            };
            let name = tool.file_name();
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .when(index > 0, |this| this.border_t_1().border_color(p.line).pt(px(8.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(240.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                                    .children(mark),
                            )
                            .child(small(detail, p)),
                    )
                    .child(button(
                        format!("browse-{name}"),
                        with_icon(widgets::FOLDER, "Browse"),
                        Look::Plain,
                        true,
                        p,
                        cx,
                        move |_, window, cx| {
                            let dialog = rfd::AsyncFileDialog::new()
                                .set_title(format!("Choose {name}"))
                                .add_filter(name, &["exe"])
                                .set_parent(window);
                            cx.spawn(async move |this, cx| {
                                if let Some(file) = dialog.pick_file().await {
                                    this.update(cx, |shell, cx| match tool.check(file.path()) {
                                        Ok(()) => {
                                            *shell.tool_path(index) = Some(file.path().to_path_buf());
                                            shell.check_tool(index, cx);
                                            shell.save_part(|saved, now| saved.tools = now.tools.clone(), cx);
                                        }
                                        Err(error) => shell.say(format!("{error:#}"), cx),
                                    })
                                    .ok();
                                }
                            })
                            .detach();
                        },
                    ))
                    .child(button(
                        format!("reset-{name}"),
                        with_icon(widgets::RESET, "Reset"),
                        Look::Plain,
                        true,
                        p,
                        cx,
                        move |shell, _, cx| {
                            *shell.tool_path(index) = None;
                            shell.check_tool(index, cx);
                            shell.save_part(|saved, now| saved.tools = now.tools.clone(), cx);
                        },
                    )),
            );
        }
        any(body)
    }

    /**
     * The path setting of the tool at `index`.
     */
    fn tool_path(&mut self, index: usize) -> &mut Option<std::path::PathBuf> {
        let tools = &mut self.settings.tools;
        match index {
            0 => &mut tools.imp,
            1 => &mut tools.exp,
            _ => &mut tools.sqlplus,
        }
    }

    /**
     * A card for one account, with its Test button and the test result.
     */
    fn account_card(&self, index: usize, body: Vec<AnyElement>, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let account = &ACCOUNTS[index];
        let test = &self.tests[index];
        let (mark, error) = match test {
            Check::Good(text) => (Some(tag(text.clone(), Tone::Good, p)), None),
            Check::Running => (Some(tag("Testing", Tone::Info, p)), None),
            Check::Bad(error) => (Some(tag("Failed", Tone::Bad, p)), Some(error.clone())),
            Check::None => (None, None),
        };
        let idle = !matches!(test, Check::Running);
        any(card(p)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(GAP)
                    .child(
                        div()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(account.title))
                            .child(small(account.detail, p)),
                    )
                    .child(div().flex().items_center().gap(px(8.)).children(mark).child(button(
                        account.test,
                        with_icon(widgets::PLUG, "Test"),
                        Look::Plain,
                        idle,
                        p,
                        cx,
                        move |s, _, cx| s.test_account(index, cx),
                    ))),
            )
            .children(body)
            .children(error.map(|error| note(Tone::Bad, p).child(error))))
    }

    /**
     * The host, port and database boxes of one account.
     */
    fn account_fields(
        &mut self,
        index: usize,
        mut items: Vec<AnyElement>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let account = &ACCOUNTS[index];
        let by_sid = (account.connection)(self).by_sid;
        let [host, port, database] = account.net;
        items.push(self.field(host));
        items.push(self.field(port));
        let open = self.menu == Some(account.by);
        items.push(any(select(
            account.by,
            "Connect using",
            BY.iter().copied(),
            by_sid as usize,
            open,
            p,
            cx,
            move |s, picked, _| {
                (ACCOUNTS[index].connection)(s).by_sid = picked == 1;
                s.tests[index] = Check::None;
            },
        )));
        items.push(any(super::widgets::labelled(BY[by_sid as usize], self.input(database))));
        self.grid(items, false, window)
    }

    /**
     * Save the connections and the typed passwords.
     */
    fn save_connections(&mut self, cx: &mut Context<Self>) {
        let copy = |saved: &mut Settings, now: &Settings| {
            saved.admin_uses_password = now.admin_uses_password;
            saved.admin = now.admin.clone();
            saved.import_connection = now.import_connection.clone();
            saved.export_connection = now.export_connection.clone();
            saved.export_uses_import_connection = now.export_uses_import_connection;
        };
        if self.save_with_passwords(copy, cx) {
            self.say("Connections and passwords saved.", cx);
        }
    }

    /**
     * Test one account in the background. An edit or another profile drops the late answer.
     */
    fn test_account(&mut self, index: usize, cx: &mut Context<Self>) {
        let settings = &self.settings;
        let shared = index == 2 && settings.export_uses_import_connection;
        let password = self.password(if shared { 1 } else { index }, cx);
        let logon = match index {
            0 => oracle::admin_logon(settings.admin_uses_password, &settings.admin, password.as_ref()),
            1 => oracle::user_logon(&settings.import_connection, password.as_ref(), "Import"),
            _ => oracle::user_logon(settings.export_source(), password.as_ref(), "Export"),
        };
        let ready = logon.and_then(|logon| Ok((logon, Tool::SqlPlus.resolve(&settings.tools)?)));
        let (logon, sqlplus) = match ready {
            Ok(ready) => ready,
            Err(error) => {
                self.tests[index] = Check::Bad(format!("{error:#}"));
                return cx.notify();
            }
        };
        self.tests[index] = Check::Running;
        let profile = self.profiles.position();
        let work = cx.background_spawn(async move {
            match workflow::test_connection(&sqlplus, &logon) {
                Ok(version) => Check::Good(format!("Connected to {version}")),
                Err(error) => Check::Bad(format!("{error:#}")),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |shell, cx| {
                if profile == shell.profiles.position() && matches!(shell.tests[index], Check::Running) {
                    shell.tests[index] = result;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
