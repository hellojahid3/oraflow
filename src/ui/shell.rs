use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight, KeyBinding, Role,
    SharedString, Task, Window, actions, div, prelude::*, px,
};

use super::dialogs::Dialog;
use super::run::RunView;
use super::text_field::{self, Edited, TextField};
use super::theme::{EDGE, GAP, Palette, RADIUS};
use super::update::Update;
use super::widgets::{self, Look, Mark, Scroller, Tone, any, button, icon, note, small, step_row, with_icon};
use crate::model::{Mode, Settings};
use crate::oracle::Tool;
use crate::profiles::Profiles;
use crate::secret::Secret;
use crate::storage::{self, AppPaths};
use crate::update::Updater;
use crate::workflow::import::{self, DumpInfo};
use crate::workflow::{self, Confirmation, Job, Kind, LOW_SPACE, Passwords, Resume, export};

actions!(oraflow, [FocusNext, FocusPrevious, CloseDialog]);

/**
 * The keyboard shortcuts of the window and its text boxes.
 */
pub fn key_bindings() -> Vec<KeyBinding> {
    let mut keys = text_field::key_bindings();
    keys.push(KeyBinding::new("tab", FocusNext, None));
    keys.push(KeyBinding::new("shift-tab", FocusPrevious, None));
    keys.push(KeyBinding::new("escape", CloseDialog, None));
    keys
}

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Import,
    Export,
    Connections,
    Tasks,
    Profiles,
    Settings,
}

type Slot = fn(&mut Settings) -> &mut String;

/**
 * Every text box that edits a setting: key, label, example and setting.
 */
const FIELDS: &[(&str, &str, &str, Slot)] = &[
    ("im.tables", "Tables to import, separated by commas", "EMPLOYEES, DEPARTMENTS", |s| &mut s.import.tables),
    ("im.from", "Schema in the dump file (FROMUSER)", "", |s| &mut s.import.from_user),
    ("im.to", "Import into schema (TOUSER)", "", |s| &mut s.import.to_user),
    ("pw.new", "New user password", "", |s| &mut s.import.new_user_password),
    ("im.roles", "Roles to grant, separated by commas", "CONNECT, RESOURCE", |s| &mut s.import.roles),
    ("im.ts", "Default tablespace", "Database default", |s| &mut s.import.default_tablespace),
    ("im.temp", "Temporary tablespace", "Database default", |s| &mut s.import.temp_tablespace),
    ("im.quota", "Tablespace quota", "UNLIMITED or 500M", |s| &mut s.import.quota),
    ("im.buffer", "Buffer size in bytes (BUFFER)", "1048576", |s| &mut s.import.buffer),
    ("im.feedback", "Show progress every N rows (FEEDBACK)", "10000", |s| &mut s.import.feedback),
    ("im.log", "Import log file (LOG)", "Automatic", |s| &mut s.import.log),
    ("im.extra", "Extra imp.exe parameters", "KEY=VALUE", |s| &mut s.import.extra),
    ("ex.owners", "Schemas to export, separated by commas", "HR, SALES", |s| &mut s.export.owners),
    ("ex.tables", "Tables to export as SCHEMA.TABLE, separated by commas", "HR.EMPLOYEES", |s| &mut s.export.tables),
    ("ex.path", "Save dump file as", "D:\\OracleDumps\\HR.dmp", |s| &mut s.export.path),
    ("ex.prefix", "Export file name prefix", "Schema name", |s| &mut s.export.prefix),
    ("ex.buffer", "Buffer size in bytes (BUFFER)", "1048576", |s| &mut s.export.buffer),
    ("ex.feedback", "Show progress every N rows (FEEDBACK)", "10000", |s| &mut s.export.feedback),
    ("ex.size", "Split dump into files of (FILESIZE)", "2GB", |s| &mut s.export.file_size),
    ("ex.query", "Export only rows matching (QUERY)", "WHERE id > 100", |s| &mut s.export.query),
    ("ex.log", "Export log file (LOG)", "Automatic", |s| &mut s.export.log),
    ("ex.extra", "Extra exp.exe parameters", "KEY=VALUE", |s| &mut s.export.extra),
    ("admin.host", "Database host", "192.168.1.10", |s| &mut s.admin.host),
    ("admin.port", "Listener port", "1521", |s| &mut s.admin.port),
    ("admin.db", "Service Name or SID", "ORCL", |s| &mut s.admin.database),
    ("import.user", "Import username", "", |s| &mut s.import_connection.user),
    ("import.host", "Database host", "192.168.1.10", |s| &mut s.import_connection.host),
    ("import.port", "Listener port", "1521", |s| &mut s.import_connection.port),
    ("import.db", "Service Name or SID", "ORCL", |s| &mut s.import_connection.database),
    ("export.user", "Export username", "", |s| &mut s.export_connection.user),
    ("export.host", "Database host", "192.168.1.10", |s| &mut s.export_connection.host),
    ("export.port", "Listener port", "1521", |s| &mut s.export_connection.port),
    ("export.db", "Service Name or SID", "ORCL", |s| &mut s.export_connection.database),
];

/**
 * Logon password boxes, in the order of the accounts. Their text goes only to the encrypted file and to a run.
 */
pub const PASSWORDS: &[(&str, &str)] =
    &[("pw.admin", "SYS password"), ("pw.import", "Import user password"), ("pw.export", "Export user password")];

#[derive(Clone, Default)]
pub enum Check {
    #[default]
    None,
    Running,
    Good(String),
    Bad(String),
}

pub struct Shell {
    pub paths: AppPaths,
    /**
     * What the screens show and a run uses.
     */
    pub settings: Settings,
    /**
     * What the settings file holds. Other changes last until the app closes.
     */
    pub profiles: Profiles,
    fields: HashMap<&'static str, Entity<TextField>>,
    pub view: View,
    pub advanced_import: bool,
    pub advanced_export: bool,
    /**
     * Why the last Execute was refused, shown above the button.
     */
    pub problem: Option<(Kind, String)>,
    /**
     * The drop-down list that is open.
     */
    pub menu: Option<&'static str>,
    pub dialog: Option<Dialog>,
    pub run: Option<RunView>,
    pub dump: Option<Result<DumpInfo, String>>,
    pub space: Option<(PathBuf, u64, u64)>,
    pub tools: [Check; 3],
    pub tests: [Check; 3],
    pub update: Update,
    /**
     * The user closed the update bar. The dot on the cog stays.
     */
    pub update_later: bool,
    pub updater: Updater,
    toast: Option<SharedString>,
    toast_timer: Task<()>,
    font: SharedString,
    focus: FocusHandle,
    dialog_focus: FocusHandle,
    scroll: Scroller,
    side_scroll: Scroller,
    pub news_scroll: Scroller,
}

impl Focusable for Shell {
    /**
     * The keyboard focus of the window itself.
     */
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shell {
    /**
     * Load the settings, make every text box and start the first checks.
     */
    pub fn new(paths: AppPaths, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (profiles, warning) = storage::load(&paths);
        let names = cx.text_system().all_font_names();
        let modern = "Segoe UI Variable Text";
        let font = if names.iter().any(|name| name == modern) { modern } else { "Segoe UI" };
        let mut shell = Self {
            paths,
            settings: profiles.current().settings.clone(),
            profiles,
            fields: HashMap::new(),
            view: View::Import,
            advanced_import: false,
            advanced_export: false,
            problem: None,
            menu: None,
            dialog: None,
            run: None,
            dump: None,
            space: None,
            tools: Default::default(),
            tests: Default::default(),
            update: Update::default(),
            update_later: false,
            updater: Updater::default(),
            toast: None,
            toast_timer: Task::ready(()),
            font: font.into(),
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            scroll: Scroller::default(),
            side_scroll: Scroller::default(),
            news_scroll: Scroller::default(),
        };
        for &(key, label, example, slot) in FIELDS {
            let field = cx.new(|cx| {
                let field = TextField::new(label, example, cx);
                if key == "pw.new" { field.masked() } else { field }
            });
            cx.subscribe(&field, move |shell, field, _: &Edited, cx| {
                *slot(&mut shell.settings) = field.read(cx).text().to_string();
                shell.edited(key, cx);
            })
            .detach();
            shell.fields.insert(key, field);
        }
        for &(key, label) in PASSWORDS {
            let field = cx.new(|cx| TextField::new(label, "", cx).masked());
            cx.subscribe(&field, move |shell, _, _: &Edited, cx| shell.edited(key, cx)).detach();
            shell.fields.insert(key, field);
        }
        for (key, field) in [
            ("profile.name", cx.new(|cx| TextField::new("Profile name", "ERP live", cx))),
            ("task.name", cx.new(|cx| TextField::new("Task name", "", cx))),
            ("task.file", cx.new(|cx| TextField::new("SQL file path", "D:\\Scripts\\after_import.sql", cx))),
            ("task.sql", cx.new(|cx| TextField::new("SQL to run", "", cx).lines())),
        ] {
            cx.subscribe(&field, |_, _, _: &Edited, cx| cx.notify()).detach();
            shell.fields.insert(key, field);
        }
        shell.show_saved_passwords(cx);
        shell.settings.export.path = export::suggested_path(&shell.settings.export);
        shell.fill_fields(cx);
        shell.check_dump(cx);
        shell.check_space(cx);
        for index in 0..3 {
            shell.check_tool(index, cx);
        }
        if let Some(warning) = warning {
            shell.say(warning, cx);
        }
        cx.observe_window_appearance(window, |_, window, _| window.refresh()).detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |shell, cx| shell.may_close(window, cx)).unwrap_or(true)
        });
        window.focus(&shell.focus, cx);
        shell
    }

    /**
     * Closing during a run asks first, because it would stop the Oracle tool.
     */
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let running = self.running().is_some();
        if running {
            self.open_dialog(Dialog::Stop, window, cx);
        }
        !running
    }

    /**
     * A text box with its label.
     */
    pub fn field(&self, key: &'static str) -> AnyElement {
        let label = FIELDS.iter().find(|field| field.0 == key).map(|field| field.1);
        let label = label.or_else(|| PASSWORDS.iter().find(|field| field.0 == key).map(|field| field.1));
        any(widgets::labelled(label.unwrap_or_default(), self.input(key)))
    }

    /**
     * The text box alone, for a caller that writes its own label.
     */
    pub fn input(&self, key: &'static str) -> AnyElement {
        any(div().w_full().debug_selector(move || key.to_string()).child(self.fields[key].clone()))
    }

    /**
     * What is typed in a text box.
     */
    pub fn text(&self, key: &'static str, cx: &App) -> String {
        self.fields[key].read(cx).text().to_string()
    }

    /**
     * Fill a text box from code.
     */
    pub fn set_text(&mut self, key: &'static str, text: &str, cx: &mut Context<Self>) {
        self.fields[key].update(cx, |field, cx| field.set_text(text, cx));
    }

    /**
     * Move the keyboard to a text box.
     */
    pub fn focus_field(&self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.fields[key].focus_handle(cx);
        window.focus(&handle, cx);
    }

    /**
     * Copy the settings into their text boxes.
     */
    pub fn fill_fields(&mut self, cx: &mut Context<Self>) {
        for &(key, _, _, slot) in FIELDS {
            let text = slot(&mut self.settings).clone();
            self.set_text(key, &text, cx);
        }
    }

    /**
     * Mark the password boxes that have a saved password.
     */
    pub fn show_saved_passwords(&mut self, cx: &mut Context<Self>) {
        for (index, (field, _)) in PASSWORDS.iter().enumerate() {
            let saved = self.profiles.current().passwords.get(index).is_some();
            let hint = if saved { "Saved password" } else { "" };
            self.fields[field].update(cx, |field, cx| field.set_placeholder(hint, cx));
        }
    }

    /**
     * Update what depends on a text box after the user changed it, and clear outdated results.
     */
    fn edited(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.problem = None;
        match key {
            "ex.path" => {
                let path = Path::new(self.settings.export.path.trim());
                self.settings.export.folder =
                    path.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
                self.check_space(cx);
            }
            "ex.owners" | "ex.tables" | "ex.prefix" => self.suggest_name(cx),
            _ => {}
        }
        for (index, account) in ["admin", "import", "export"].into_iter().enumerate() {
            let connection = key.strip_prefix(account).is_some_and(|rest| rest.starts_with('.'));
            if connection || key.strip_prefix("pw.") == Some(account) {
                self.tests[index] = Check::None;
            }
        }
        cx.notify();
    }

    /**
     * Follow the schema in the file name while the name is still a suggested one.
     * A suggested name ends with `_YYYYMMDD_HHMM`.
     */
    pub fn suggest_name(&mut self, cx: &mut Context<Self>) {
        let name = Path::new(&self.settings.export.path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let date = name.len().checked_sub(14).and_then(|at| name.get(at..)).unwrap_or_default();
        let suggested = date.len() == 14
            && date.bytes().enumerate().all(|(i, b)| if i == 0 || i == 9 { b == b'_' } else { b.is_ascii_digit() });
        if suggested || name.is_empty() {
            self.settings.export.path = export::suggested_path(&self.settings.export);
            let path = self.settings.export.path.clone();
            self.set_text("ex.path", &path, cx);
        }
    }

    /**
     * Use a file as the dump to import. Other file types are refused.
     */
    pub fn set_dump(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("dmp")) {
            return self.say("Choose a .dmp file.", cx);
        }
        self.settings.import.dump = path.display().to_string();
        self.problem = None;
        self.check_dump(cx);
        cx.notify();
    }

    /**
     * Read size and version of the chosen dump in the background.
     */
    pub fn check_dump(&mut self, cx: &mut Context<Self>) {
        self.dump = None;
        let path = self.settings.import.dump.clone();
        if path.is_empty() {
            return;
        }
        let file = PathBuf::from(&path);
        let work = cx.background_spawn(async move { import::inspect(&file).map_err(|error| format!("{error:#}")) });
        cx.spawn(async move |this, cx| {
            let info = work.await;
            this.update(cx, |shell, cx| {
                if shell.settings.import.dump == path {
                    shell.dump = Some(info);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /**
     * Read the free space of the export drive in the background.
     */
    pub fn check_space(&mut self, cx: &mut Context<Self>) {
        let folder = PathBuf::from(&self.settings.export.folder);
        if self.space.as_ref().is_some_and(|(known, ..)| *known == folder) {
            return;
        }
        self.space = None;
        let asked = folder.clone();
        let work = cx.background_spawn(async move { export::disk_space(&asked) });
        cx.spawn(async move |this, cx| {
            let space = work.await;
            this.update(cx, |shell, cx| {
                if Path::new(&shell.settings.export.folder) == folder {
                    shell.space = space.map(|(free, total)| (folder, free, total));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /**
     * Find one Oracle tool and its version in the background.
     */
    pub fn check_tool(&mut self, index: usize, cx: &mut Context<Self>) {
        self.tools[index] = Check::Running;
        let tools = self.settings.tools.clone();
        let asked = tools.clone();
        let work = cx.background_spawn(async move {
            let tool = [Tool::Imp, Tool::Exp, Tool::SqlPlus][index];
            match tool.resolve(&tools) {
                Ok(path) => {
                    let version = tool.version(&path);
                    let version = version.map_or("Version not known".into(), |version| format!("Version {version}"));
                    Check::Good(format!("{version}\n{}", path.display()))
                }
                Err(error) => Check::Bad(format!("{error:#}")),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |shell, cx| {
                if shell.settings.tools == asked {
                    shell.tools[index] = result;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /**
     * The typed password, or the saved one.
     */
    pub fn password(&self, index: usize, cx: &App) -> Option<Secret> {
        let field = self.fields[PASSWORDS[index].0].read(cx);
        if field.text().is_empty() {
            self.profiles.current().passwords.get(index)
        } else {
            Some(Secret::new(field.text()))
        }
    }

    /**
     * Save a part of the settings as `save_part` does, together with the typed passwords.
     * Empty boxes keep the saved password.
     */
    pub fn save_with_passwords(&mut self, copy: fn(&mut Settings, &Settings), cx: &mut Context<Self>) -> bool {
        let mut next = self.profiles.clone();
        let profile = next.current_mut();
        copy(&mut profile.settings, &self.settings);
        for (index, (field, _)) in PASSWORDS.iter().enumerate() {
            let password = Secret::new(self.text(field, cx));
            if !password.expose().is_empty() {
                *profile.passwords.slot(index) = password;
            }
        }
        if !self.save_profiles(next, cx) {
            return false;
        }
        self.clear_passwords(cx);
        true
    }

    /**
     * Empty the password boxes and mark those with a saved password.
     */
    pub fn clear_passwords(&mut self, cx: &mut Context<Self>) {
        for (field, _) in PASSWORDS {
            self.set_text(field, "", cx);
        }
        self.show_saved_passwords(cx);
    }

    /**
     * Save one part of the settings in the profile in use. `copy` takes it from the current settings,
     * so that unsaved changes on other screens stay out of the file.
     */
    pub fn save_part(&mut self, copy: fn(&mut Settings, &Settings), cx: &mut Context<Self>) -> bool {
        let mut next = self.profiles.clone();
        copy(&mut next.current_mut().settings, &self.settings);
        self.save_profiles(next, cx)
    }

    /**
     * Write all profiles to the settings file. The chosen dump file is not part of a profile.
     */
    pub fn save_profiles(&mut self, mut next: Profiles, cx: &mut Context<Self>) -> bool {
        next.current_mut().settings.import.dump.clear();
        let result = storage::save(&self.paths, &next);
        match &result {
            Ok(()) => self.profiles = next,
            Err(error) => self.say(format!("{error:#}"), cx),
        }
        result.is_ok()
    }

    /**
     * Show a short message at the bottom of the window.
     */
    pub fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            this.update(cx, |shell, cx| {
                shell.toast = None;
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /**
     * The kind of run in progress, if any.
     */
    pub fn running(&self) -> Option<Kind> {
        self.run.as_ref().filter(|run| run.result.is_none()).map(|run| run.kind)
    }

    /**
     * Check the form, then ask the user to confirm the run.
     */
    pub fn request_run(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.running().is_some() {
            return self.say("Another run is in progress. Only one can run at a time.", cx);
        }
        let form = &self.settings.import;
        if kind == Kind::Import && form.mode != Mode::Full {
            let missing = if form.from_user.trim().is_empty() {
                Some("im.from")
            } else {
                import::target(form).is_empty().then_some("im.to")
            };
            if let Some(key) = missing {
                self.advanced_import = true;
                self.problem = Some((kind, "Enter the schema in the dump file and the schema to import into.".into()));
                self.focus_field(key, window, cx);
                return cx.notify();
            }
        }
        match self
            .job(kind, self.settings.clone(), Resume::default(), cx)
            .and_then(|job| workflow::precheck(kind, &job).map(|()| job))
        {
            Ok(job) => {
                self.problem = None;
                self.open_dialog(Dialog::Confirm { kind, job: Box::new(job), risks: false, tasks: false }, window, cx);
            }
            Err(error) => {
                self.problem = Some((kind, format!("{error:#}")));
                cx.notify();
            }
        }
    }

    /**
     * Collect the passwords and required confirmation for a run with these settings.
     */
    pub fn job(&self, kind: Kind, settings: Settings, resume: Resume, cx: &App) -> Result<Job> {
        let new_user = &settings.import.new_user_password;
        Ok(Job {
            passwords: Passwords {
                admin: self.password(0, cx),
                import: self.password(1, cx),
                export: self.password(2, cx),
                new_user: (!new_user.is_empty()).then(|| Secret::new(new_user.clone())),
            },
            confirmation: match kind {
                Kind::Import => import::required_confirmation(&settings, resume.from),
                Kind::Export => Confirmation::default(),
            },
            settings,
            resume,
            paths: self.paths.clone(),
            low_space: LOW_SPACE,
        })
    }

    /**
     * Open a dialog and give it the keyboard.
     */
    pub fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.dialog = Some(dialog);
        window.focus(&self.dialog_focus, cx);
        cx.notify();
    }

    /**
     * Close the dialog and give the keyboard back to the window.
     */
    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /**
     * Switch to another screen, scrolled to the top.
     */
    pub fn show(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.menu = None;
        self.scroll = Scroller::default();
        self.side_scroll = Scroller::default();
        cx.notify();
    }

    /**
     * Move the keyboard to the next or previous control. An open dialog keeps it inside.
     */
    fn step_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        for _ in 0..200 {
            if forward {
                window.focus_next(cx)
            } else {
                window.focus_prev(cx)
            }
            if self.dialog.is_none() || self.dialog_focus.contains_focused(window, cx) {
                break;
            }
        }
    }

    /**
     * Lay out boxes in as many equal columns as fit, at least 210px each.
     */
    pub fn grid(&self, items: Vec<AnyElement>, beside_plan: bool, window: &Window) -> AnyElement {
        let mut room = window.viewport_size().width.min(px(1112.)) - EDGE * 2. - px(34.);
        if beside_plan && wide(window) {
            room -= px(292.);
        }
        let columns = (((room + GAP) / px(222.)) as u16).clamp(1, items.len().max(1) as u16);
        any(div().grid().grid_cols(columns).gap(GAP).items_end().children(items))
    }

    /**
     * A screen with its heading, its cards and an optional card at the side.
     */
    pub fn page(
        &self,
        heading: impl IntoElement,
        cards: Vec<AnyElement>,
        side: Option<AnyElement>,
        p: Palette,
        window: &Window,
    ) -> AnyElement {
        let stack = |cards: Vec<AnyElement>| div().flex().flex_col().gap(GAP).pb(EDGE).children(cards);
        let body = match side {
            Some(side) if wide(window) => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .max_w(px(1080.))
                .mx_auto()
                .flex()
                .gap(GAP)
                .child(self.scroll.view("cards", stack(cards), -EDGE, p))
                .child(div().w(px(280.)).flex_none().flex().flex_col().child(self.side_scroll.view(
                    "side",
                    stack(vec![side]),
                    -EDGE,
                    p,
                ))),
            side => {
                let mut cards = cards;
                cards.extend(side);
                div().flex_1().min_h_0().w_full().flex().child(self.scroll.view(
                    "cards",
                    stack(cards).w_full().max_w(px(1080.)).mx_auto(),
                    -EDGE,
                    p,
                ))
            }
        };
        any(div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(EDGE)
            .pt(px(16.))
            .child(div().w_full().max_w(px(1080.)).mx_auto().pb(GAP).flex_none().child(heading))
            .child(body))
    }

    /**
     * The planned steps, with skipped ones and why.
     */
    pub fn plan_list(&self, kind: Kind, p: Palette) -> AnyElement {
        any(div().children(workflow::plan(kind, &self.settings, None).into_iter().map(|step| {
            let (mark, colors, ink) = match (&step.skip, step.risky) {
                (Some(_), _) => (Mark::Dash, (p.track, p.mute), p.mute),
                (None, true) => (Mark::Alert, (p.bad_back, p.bad), p.bad),
                (None, false) => (Mark::Dot, (p.soft, p.accent), p.ink),
            };
            let why = step.skip.map(|reason| format!("Skipped: {reason}"));
            step_row(mark, colors, ink, step.name, why, None, p)
        })))
    }

    /**
     * The message about what is wrong in a form, if any.
     */
    pub fn problem_note(&self, kind: Kind, p: Palette) -> Option<AnyElement> {
        let (_, text) = self.problem.as_ref().filter(|(of, _)| *of == kind)?;
        Some(any(note(Tone::Bad, p).debug_selector(|| "problem".into()).child(text.clone())))
    }

    /**
     * The tabs at the top of the window.
     */
    fn navigation(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div().id("tabs").flex_1().min_w_0().flex().items_center().gap(px(2.)).overflow_x_scroll();
        for (id, view, label, shape, kind) in [
            ("tab-import", View::Import, "Import", widgets::IMPORT, Some(Kind::Import)),
            ("tab-export", View::Export, "Export", widgets::EXPORT, Some(Kind::Export)),
            ("tab-connections", View::Connections, "Connections", widgets::PLUG, None),
            ("tab-tasks", View::Tasks, "Post script", widgets::SCRIPT, None),
            ("tab-profiles", View::Profiles, "Profiles", widgets::FOLDER, None),
        ] {
            let on = self.view == view;
            let running = kind.is_some() && self.running() == kind;
            bar = bar.child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .role(Role::Tab)
                    .aria_label(if running { format!("{label} (running)") } else { label.to_string() })
                    .aria_selected(on)
                    .tab_index(0)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(RADIUS)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .text_color(if on { p.accent } else { p.mute })
                    .when(on, |this| this.bg(p.soft).font_weight(FontWeight::SEMIBOLD))
                    .when(!on, |this| this.hover(move |style| style.bg(p.track)))
                    .focus_visible(move |style| style.border_color(p.ink))
                    .child(icon(shape, 16.).text_color(if on { p.accent } else { p.mute }))
                    .child(label)
                    .children(running.then(|| div().flex_none().size(px(8.)).rounded_full().bg(p.accent)))
                    .on_click(cx.listener(move |shell, _, _, cx| shell.show(view, cx))),
            );
        }
        div()
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(EDGE)
            .py(px(4.))
            .bg(p.card)
            .border_b_1()
            .border_color(p.line)
            .child(bar)
            .child(self.settings_tab(p, cx))
    }

    /**
     * The cog at the right end of the tabs. A dot on it tells about an update.
     */
    fn settings_tab(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.view == View::Settings;
        let news = self.has_update();
        let label = if news { "Settings, update available" } else { "Settings" };
        let dot = div().absolute().top(px(3.)).right(px(3.)).size(px(8.)).rounded_full().bg(p.accent);
        div()
            .id("tab-settings")
            .debug_selector(|| "tab-settings".into())
            .role(Role::Tab)
            .aria_label(label)
            .aria_selected(on)
            .tab_index(0)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(RADIUS)
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when(on, |this| this.bg(p.soft))
            .when(!on, |this| this.hover(move |style| style.bg(p.track)))
            .focus_visible(move |style| style.border_color(p.ink))
            .child(icon(widgets::COG, 18.).text_color(if on { p.accent } else { p.mute }))
            .children(news.then(|| dot.debug_selector(|| "update-dot".into())))
            .tooltip(move |_, cx| cx.new(|_| widgets::Tip(label)).into())
            .on_click(cx.listener(|shell, _, _, cx| shell.show(View::Settings, cx)))
    }
}

/**
 * Whether there is room for a card at the side.
 */
fn wide(window: &Window) -> bool {
    window.viewport_size().width > px(900.)
}

/**
 * A page title with an optional line under it and buttons at the right.
 */
pub fn heading(
    title: impl Into<SharedString>,
    detail: Option<String>,
    buttons: Vec<AnyElement>,
    p: Palette,
) -> AnyElement {
    any(div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(GAP)
        .child(
            div()
                .min_w_0()
                .child(
                    div().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(title.into()),
                )
                .children(detail.map(|text| small(text, p))),
        )
        .child(div().flex().flex_wrap().gap(px(8.)).children(buttons)))
}

/**
 * The Show or Hide advanced options button beside a page title.
 */
pub fn advanced_button(
    id: &'static str,
    shown: bool,
    p: Palette,
    cx: &mut Context<Shell>,
    flip: fn(&mut Shell),
) -> AnyElement {
    let (shape, label) =
        if shown { (widgets::LESS, "Hide advanced options") } else { (widgets::CHEVRON, "Show advanced options") };
    any(button(id, with_icon(shape, label), Look::Plain, true, p, cx, move |shell, _, cx| {
        flip(shell);
        cx.notify();
    })
    .aria_expanded(shown))
}

/**
 * The button that keeps the options of a screen for the next time.
 */
pub fn save_button(p: Palette, cx: &mut Context<Shell>, copy: fn(&mut Settings, &Settings)) -> AnyElement {
    any(button(
        "save-options",
        with_icon(widgets::SAVE, "Save options"),
        Look::Plain,
        true,
        p,
        cx,
        move |shell, _, cx| {
            if shell.save_part(copy, cx) {
                shell.say("Options saved. They will be filled in next time.", cx);
            }
        },
    ))
}

impl Render for Shell {
    /**
     * Draw the current screen with any dialog and message over it.
     */
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(window);
        let run = self.run.as_ref().map(|run| run.kind);
        let page = match self.view {
            View::Import if run == Some(Kind::Import) => self.run_page(p, window, cx),
            View::Export if run == Some(Kind::Export) => self.run_page(p, window, cx),
            View::Import => self.import_page(p, window, cx),
            View::Export => self.export_page(p, window, cx),
            View::Connections => self.connections_page(p, window, cx),
            View::Tasks => self.tasks_page(p, window, cx),
            View::Profiles => self.profiles_page(p, window, cx),
            View::Settings => self.settings_page(p, window, cx),
        };
        let dialog = self.dialog_view(p, cx).map(|content| {
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(gpui::black().opacity(0.5))
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.))
                .child(
                    div()
                        .id("dialog")
                        .debug_selector(|| "dialog".into())
                        .role(Role::Dialog)
                        .track_focus(&self.dialog_focus)
                        .w_full()
                        .max_w(px(480.))
                        .max_h_full()
                        .overflow_y_scroll()
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(GAP)
                        .bg(p.card)
                        .rounded(px(8.))
                        .shadow_lg()
                        .child(content),
                )
        });
        div()
            .id("app")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(p.back)
            .text_color(p.ink)
            .font_family(self.font.clone())
            .text_size(px(14.))
            .line_height(px(20.))
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| shell.step_focus(true, window, cx)))
            .on_action(cx.listener(|shell, _: &FocusPrevious, window, cx| shell.step_focus(false, window, cx)))
            .on_action(cx.listener(|shell, _: &CloseDialog, window, cx| {
                if shell.menu.take().is_some() {
                    cx.notify();
                } else if shell.dialog.is_some() {
                    shell.close_dialog(window, cx);
                }
            }))
            .on_drop(cx.listener(|shell, files: &ExternalPaths, _, cx| {
                let showing_run = shell.run.as_ref().is_some_and(|run| run.kind == Kind::Import);
                let free = shell.view == View::Import && shell.dialog.is_none() && !showing_run;
                if let Some(file) = files.paths().first().filter(|_| free) {
                    shell.set_dump(file, cx);
                }
            }))
            .child(self.navigation(p, cx))
            .children(self.update_bar(p, cx))
            .child(page)
            .children(dialog)
            .children(self.toast.clone().map(|text| {
                div().absolute().bottom(px(22.)).left_0().right_0().flex().justify_center().px(px(16.)).child(
                    div()
                        .id("toast")
                        .debug_selector(|| "toast".into())
                        .role(Role::Status)
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(RADIUS)
                        .bg(p.ink)
                        .text_color(p.back)
                        .child(text),
                )
            }))
    }
}
