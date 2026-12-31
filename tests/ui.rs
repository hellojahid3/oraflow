mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{Entity, ExternalPaths, FileDropEvent, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use oraflow::model::{Mode, Settings, SqlSource, SqlTask, Strategy};
use oraflow::storage::{self, AppPaths};
use oraflow::ui::{Shell, Update, key_bindings};
use oraflow::update::{Updater, sha256};
use oraflow::workflow::End;

struct App<'a> {
    dir: tempfile::TempDir,
    shell: Entity<Shell>,
    cx: &'a mut VisualTestContext,
}

/**
 * Open the window on a new folder, with settings changed by `change`.
 */
fn open<'a>(options: &str, cx: &'a mut TestAppContext, change: fn(&mut Settings)) -> App<'a> {
    let (dir, mut settings) = common::mock_tools(options);
    settings.export.folder = dir.path().join("out").display().to_string();
    change(&mut settings);
    let paths = AppPaths::in_folder(dir.path().join("data"));
    let dump = PathBuf::from(&settings.import.dump);
    storage::save(&paths, &settings.into()).unwrap();
    cx.executor().allow_parking();
    cx.update(|cx| cx.bind_keys(key_bindings()));
    let (shell, cx) = cx.add_window_view(|window, cx| Shell::new(paths, window, cx));
    let mut app = App { dir, shell, cx };
    app.resize(1300., 2600.);
    if !dump.as_os_str().is_empty() {
        app.shell.update(app.cx, |shell, cx| shell.set_dump(&dump, cx));
    }
    app
}

impl App<'_> {
    /**
     * Give the window another size.
     */
    fn resize(&mut self, width: f32, height: f32) {
        self.cx.simulate_resize(size(px(width), px(height)));
        self.cx.run_until_parked();
    }

    /**
     * Whether a control is on the screen.
     */
    fn shown(&mut self, id: &'static str) -> bool {
        self.cx.run_until_parked();
        self.cx.debug_bounds(id).is_some()
    }

    /**
     * Click the middle of a control.
     */
    fn click(&mut self, id: &'static str) {
        self.cx.run_until_parked();
        let bounds = self.cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not shown"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    /**
     * Replace the text of a box by typing.
     */
    fn write(&mut self, id: &'static str, text: &str) {
        self.click(id);
        self.cx.simulate_keystrokes("ctrl-a");
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    /**
     * Press keys.
     */
    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /**
     * Read something from the window's state.
     */
    fn read<R>(&mut self, read: impl FnOnce(&Shell) -> R) -> R {
        self.shell.read_with(self.cx, |shell, _| read(shell))
    }

    /**
     * The message about a form, or an empty string.
     */
    fn problem(&mut self) -> String {
        self.read(|shell| shell.problem.as_ref().map(|(_, text)| text.clone()).unwrap_or_default())
    }

    /**
     * Type a password for every account.
     */
    fn type_passwords(&mut self) {
        self.click("tab-connections");
        for id in ["pw.admin", "pw.import", "pw.export"] {
            self.write(id, "Secret#1");
        }
    }

    /**
     * Let the clock of the window follow the real run until `done`.
     */
    fn wait(&mut self, what: &str, done: impl Fn(&Shell) -> bool) {
        let started = Instant::now();
        while !self.read(&done) {
            assert!(started.elapsed() < Duration::from_secs(40), "no {what}");
            std::thread::sleep(Duration::from_millis(20));
            self.cx.executor().advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
        }
    }

    /**
     * Wait for the run to end and return how it ended.
     */
    fn finish(&mut self) -> End {
        self.wait("result", |shell| shell.run.as_ref().is_some_and(|run| run.result.is_some()));
        self.read(|shell| shell.run.as_ref().unwrap().result.as_ref().unwrap().end)
    }

    /**
     * What the mock tools were asked to do.
     */
    fn calls(&self) -> String {
        fs::read_to_string(self.dir.path().join("calls.txt")).unwrap_or_default()
    }
}

/**
 * No control is cut off or outside the margins at any width.
 */
#[gpui::test]
fn controls_fit_at_every_window_size(cx: &mut TestAppContext) {
    let mut app = open("", cx, |settings| {
        settings.import.strategy = Strategy::DropRecreate;
        settings.import.grant_roles = true;
        settings.import.mode = Mode::Tables;
        settings.tasks.push(SqlTask {
            name: "A task with quite a long name to see how it wraps".into(),
            source: SqlSource::Inline("SELECT 1 FROM dual;".into()),
            enabled: true,
            stop_on_failure: true,
        });
    });
    app.click("advanced-import");
    app.click("tab-export");
    app.click("advanced-export");
    let screens: [(&str, &[&str]); 6] = [
        (
            "tab-import",
            &[
                "save-options",
                "advanced-import",
                "pick-dump",
                "run-import",
                "im.tables",
                "im.from",
                "im.to",
                "pw.new",
                "im.quota",
                "im.extra",
                "im-compile",
            ],
        ),
        (
            "tab-export",
            &[
                "save-options",
                "advanced-export",
                "ex.owners",
                "ex.path",
                "pick-output",
                "run-export",
                "ex-triggers",
                "ex-statistics",
                "ex.query",
                "ex-direct",
            ],
        ),
        (
            "tab-connections",
            &[
                "browse-imp.exe",
                "reset-sqlplus.exe",
                "test-admin",
                "admin.db",
                "by-import",
                "export.db",
                "save-connections",
            ],
        ),
        ("tab-tasks", &["add-task", "task-up-0", "task-edit-0", "task-delete-0"]),
        ("tab-profiles", &["profile-new", "profile-reset-0", "profile-rename-0", "profile-delete-0"]),
        ("tab-settings", &["tab-settings", "check-update"]),
    ];
    for width in [560., 700., 901., 1120., 1900.] {
        app.resize(width, 4000.);
        for (tab, pair) in [
            ("tab-import", ["save-options", "advanced-import"]),
            ("tab-export", ["save-options", "advanced-export"]),
            ("tab-connections", ["browse-imp.exe", "reset-imp.exe"]),
        ] {
            app.click(tab);
            let [left, right] = pair.map(|id| app.cx.debug_bounds(id).unwrap());
            assert_eq!(left.top(), right.top(), "{pair:?} at {width}");
        }
        for (tab, ids) in screens {
            app.resize(1300., 4000.);
            app.click(tab);
            app.resize(width, 4000.);
            for id in ids.iter().copied() {
                let bounds = app.cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is missing at {width}"));
                assert!(bounds.left() >= px(8.) && bounds.right() <= px(width - 8.), "{id} at {width}: {bounds:?}");
                assert!(bounds.size.width >= px(32.) && bounds.size.height >= px(20.), "{id} at {width}: {bounds:?}");
                assert!(bounds.bottom() <= px(4000.), "{id} at {width}: {bounds:?}");
            }
        }
    }
}

/**
 * Dragging the scroll bar moves the page in a small window.
 */
#[gpui::test]
fn small_window_scrolls_with_wheel_and_scroll_bar(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.resize(560., 480.);
    app.click("advanced-import");
    let top = |app: &mut App| app.cx.debug_bounds("run-import").unwrap().top();
    let before = top(&mut app);
    app.cx.simulate_mouse_down(point(px(556.), px(250.)), gpui::MouseButton::Left, Modifiers::none());
    app.cx.simulate_mouse_move(point(px(556.), px(440.)), gpui::MouseButton::Left, Modifiers::none());
    app.cx.simulate_mouse_up(point(px(556.), px(440.)), gpui::MouseButton::Left, Modifiers::none());
    app.cx.run_until_parked();
    assert!(top(&mut app) < before, "the scroll bar does not move the page");
}

/**
 * Only a .dmp file is taken, and the box that needs text gets the keyboard.
 */
#[gpui::test]
fn import_asks_for_what_is_missing(cx: &mut TestAppContext) {
    let mut app = open("exists=HR", cx, |settings| {
        settings.import.dump.clear();
        settings.import.from_user.clear();
    });
    app.click("run-import");
    assert!(!app.shown("dialog") && !app.shown("problem"), "Execute must be off without a file");

    let dump = app.dir.path().join("a.dmp");
    let position = point(px(200.), px(200.));
    for path in ["notes.txt", "a.dmp"] {
        let paths = ExternalPaths([app.dir.path().join(path)].into_iter().collect());
        app.cx.simulate_event(FileDropEvent::Entered { position, paths });
        app.cx.simulate_event(FileDropEvent::Submit { position });
        let taken = app.read(|shell| PathBuf::from(&shell.settings.import.dump));
        assert_eq!(taken == dump, path == "a.dmp");
    }

    app.click("run-import");
    assert!(app.problem().contains("schema in the dump file"));
    app.cx.simulate_input("HR");
    assert_eq!(app.read(|shell| shell.settings.import.from_user.clone()), "HR");
    assert_eq!(app.problem(), "");
    app.click("run-import");
    assert!(app.shown("problem") || app.shown("dialog"));
}

/**
 * A risky import starts only after both ticks, and the saved file is encrypted.
 *
 * Only the new user password is kept in that file, by choice.
 */
#[gpui::test]
fn risky_import_needs_both_ticks(cx: &mut TestAppContext) {
    let mut app = open("exists=HR_TEST\nname=Role CONNECT", cx, |settings| {
        settings.import.to_user = "HR_TEST".into();
        settings.import.roles = "CONNECT".into();
        settings.tasks.push(SqlTask {
            name: "Fix up".into(),
            source: SqlSource::Inline("TASK_1;".into()),
            enabled: true,
            stop_on_failure: true,
        });
    });
    app.type_passwords();
    app.click("tab-import");
    app.click("advanced-import");
    app.click("im-target-3");
    app.write("pw.new", "NewPw#4");
    app.click("save-options");
    app.click("run-import");
    assert_eq!(app.problem(), "");
    for tick in ["accept-risks", "accept-tasks"] {
        app.click("start-run");
        assert!(app.shown("dialog"), "started before {tick}");
        app.click(tick);
    }
    assert_eq!(app.calls(), "");
    app.click("start-run");
    assert!(!app.shown("dialog") && app.shown("cancel-run"));
    assert_eq!(app.finish(), End::Success);
    assert!(app.shown("result") && app.shown("open-log"));
    let calls = app.calls();
    assert!(calls.contains("DROP USER") && calls.contains("CREATE USER") && calls.contains("TASK_1"), "{calls}");
    let folder = app.dir.path().join("data");
    let file = String::from_utf8_lossy(&fs::read(folder.join("oraflow.dat")).unwrap()).into_owned();
    assert!(!file.contains("NewPw#4") && !file.contains("HR_TEST"), "the file is not encrypted");
    let saved = format!("{:?}", storage::load(&AppPaths::in_folder(folder)).0);
    assert!(saved.contains("DropRecreate") && saved.contains("NewPw#4") && !saved.contains("Secret#1"));
    app.click("new-run");
    assert!(app.shown("run-import"));
}

/**
 * The suggested name follows the schema, a typed one stays, and the new dump opens in Import.
 *
 * A warning is fine too, because the test computer may have little free space.
 */
#[gpui::test]
fn exported_file_can_be_imported_next(cx: &mut TestAppContext) {
    let mut app = open("exists=HR", cx, |settings| settings.import.from_user.clear());
    app.type_passwords();
    app.click("tab-export");
    app.write("ex.owners", "SALES");
    let path = app.read(|shell| shell.settings.export.path.clone());
    assert!(path.contains("SALES_"), "the suggested name must follow the schema: {path}");
    app.click("advanced-export");
    app.write("ex.prefix", "ERP-live/ ");
    app.click("save-options");
    let path = app.read(|shell| shell.settings.export.path.clone());
    assert!(path.contains("ERP-live_") && !path.contains("SALES"), "the prefix must start the name: {path}");
    let saved = storage::load(&AppPaths::in_folder(app.dir.path().join("data"))).0;
    assert_eq!(saved.current().settings.export.prefix, "ERP-live/ ");
    app.click("ex.prefix");
    app.keys("ctrl-a backspace");
    let path = app.read(|shell| shell.settings.export.path.clone());
    assert!(path.contains("SALES_"), "without a prefix the schema must start the name: {path}");
    app.click("advanced-export");
    let path = app.dir.path().join("out").join("mine.dmp");
    app.write("ex.path", &path.display().to_string());
    app.write("ex.owners", "HR");
    assert_eq!(app.read(|shell| PathBuf::from(&shell.settings.export.path)), path, "a typed name must stay");
    app.click("run-export");
    assert_eq!(app.problem(), "");
    app.click("start-run");
    assert!(matches!(app.finish(), End::Success | End::Warning));
    app.click("import-dump");
    assert!(app.shown("run-import"));
    app.click("save-options");
    let form = app.read(|shell| shell.settings.import.clone());
    assert_eq!((PathBuf::from(form.dump), form.from_user.as_str()), (path, "HR"));
}

/**
 * A second run and closing are refused during a run, and stopping leaves a file that can be deleted.
 */
#[gpui::test]
fn export_can_be_stopped_and_its_file_deleted(cx: &mut TestAppContext) {
    let mut app = open("exists=HR\ntool=hang", cx, |_| {});
    app.type_passwords();
    app.click("tab-export");
    let path = app.read(|shell| PathBuf::from(&shell.settings.export.path));
    app.click("run-export");
    app.click("start-run");
    let file = path.clone();
    app.wait("dump data", move |_| file.metadata().is_ok_and(|info| info.len() > 0));

    app.click("tab-import");
    app.click("run-import");
    assert!(app.shown("toast") && !app.shown("dialog"), "a second run must be refused");
    assert!(!app.cx.simulate_close(), "the window must not close during a run");
    app.click("keep-running");
    app.click("tab-export");
    app.click("cancel-run");
    app.click("stop-now");
    assert_eq!(app.finish(), End::Cancelled);
    assert!(path.exists() && app.shown("result"));
    app.click("delete-incomplete");
    assert!(!path.exists() && !app.shown("delete-incomplete"));
    assert!(app.cx.simulate_close());
}

/**
 * Tasks can be added, moved, turned off, edited and deleted, and each change is saved.
 */
#[gpui::test]
fn sql_tasks_can_be_managed(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.click("tab-tasks");
    for name in ["First", "Second"] {
        app.click("add-task");
        app.click("save-task");
        assert!(app.shown("dialog"), "an empty task was saved");
        app.write("task.name", name);
        app.write("task.sql", "SELECT 1 FROM dual;");
        app.click("task-stop");
        app.click("save-task");
        assert!(!app.shown("dialog"));
    }
    app.click("task-down-0");
    app.click("task-flip-0");
    app.click("task-edit-1");
    app.click("task-source-1");
    app.write("task.file", "C:\\after.sql");
    app.click("save-task");
    let paths = AppPaths::in_folder(app.dir.path().join("data"));
    let tasks = storage::load(&paths).0.current().settings.tasks.clone();
    assert_eq!((tasks[0].name.as_str(), tasks[0].enabled, tasks[0].stop_on_failure), ("Second", false, false));
    assert!(
        tasks[1].name == "First" && matches!(&tasks[1].source, SqlSource::File(path) if path.ends_with("after.sql"))
    );
    app.click("task-delete-0");
    assert_eq!(storage::load(&paths).0.current().settings.tasks.len(), 1);
}

/**
 * Only options of the saved screen are in the file.
 */
#[gpui::test]
fn saved_options_come_back_and_others_do_not(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.click("advanced-import");
    app.write("im.from", "SALES");
    app.write("im.buffer", "2048");
    app.click("im-ignore");
    app.click("save-options");
    assert!(app.shown("toast"));
    app.click("im-destroy");
    app.click("tab-export");
    app.write("ex.owners", "UNSAVED");
    app.click("tab-connections");
    app.click("reset-imp.exe");

    let paths = AppPaths::in_folder(app.dir.path().join("data"));
    let (again, _) = app.cx.add_window_view(|window, cx| Shell::new(paths, window, cx));
    let settings = again.read_with(app.cx, |shell, _| shell.settings.clone());
    let form = settings.import;
    assert_eq!((form.from_user.as_str(), form.buffer.as_str()), ("SALES", "2048"));
    assert!(form.ignore && !form.destroy);
    assert_eq!((settings.export.owners.as_str(), settings.tools.imp), ("HR", None));
}

/**
 * Each profile fills every screen with its own values and passwords, and deleting one leaves the others.
 */
#[gpui::test]
fn profiles_keep_their_own_values_and_passwords(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    let old_user = app.read(|shell| shell.settings.import_connection.user.clone());
    app.click("tab-profiles");
    app.click("profile-delete-0");
    assert!(!app.shown("dialog"), "the only profile can be deleted");
    app.type_passwords();
    app.click("save-connections");

    app.click("tab-profiles");
    app.click("profile-new");
    app.write("profile.name", "default");
    app.click("profile-save");
    assert!(app.shown("dialog"), "a name was used twice");
    app.write("profile.name", "ERP live");
    app.click("profile-save");
    assert!(!app.shown("dialog") && app.shown("save-connections"));
    let saved = |app: &mut App| {
        app.shell.read_with(app.cx, |shell, cx| {
            let password = shell.password(1, cx).map(|password| password.expose().to_string());
            (shell.profiles.current().name.clone(), password, shell.settings.import_connection.user.clone())
        })
    };
    assert_eq!(saved(&mut app), ("ERP live".into(), None, String::new()));
    assert!(app.read(|shell| shell.settings.tools.imp.is_some()), "the tools were not kept");
    app.write("pw.import", "Live#1");
    app.write("import.user", "ERP");
    app.click("save-connections");

    app.click("tab-profiles");
    app.click("profile-use-0");
    assert_eq!(saved(&mut app), ("Default".into(), Some("Secret#1".into()), old_user.clone()));
    app.click("tab-profiles");
    app.click("profile-use-1");
    assert_eq!(saved(&mut app), ("ERP live".into(), Some("Live#1".into()), "ERP".into()));
    let file = fs::read(app.dir.path().join("data").join("oraflow.dat")).unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("Live#1"), "the file is not encrypted");

    app.click("profile-delete-1");
    assert!(app.shown("dialog"));
    app.click("delete-profile");
    assert_eq!(saved(&mut app), ("Default".into(), Some("Secret#1".into()), old_user));
    for name in ["oraflow.dat", "oraflow.bak"] {
        fs::copy(app.dir.path().join("data").join(name), app.dir.path().join("oraflow.dat")).unwrap();
        let left = storage::load(&AppPaths::in_folder(app.dir.path().to_path_buf())).0;
        assert_eq!(left.list().len(), 1, "{name} still has the deleted profile");
    }
}

/**
 * Unsaved changes are never lost or saved without asking, and a copy starts with everything.
 */
#[gpui::test]
fn leaving_a_profile_asks_about_unsaved_changes(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.click("tab-profiles");
    app.click("profile-new");
    app.click("profile-copy");
    app.write("profile.name", "Copy");
    app.click("profile-save");
    let names =
        |app: &mut App| app.read(|shell| (shell.profiles.current().name.clone(), shell.settings.export.owners.clone()));
    assert_eq!(names(&mut app), ("Copy".into(), "HR".into()));
    app.click("tab-export");
    app.write("ex.owners", "SALES");
    app.click("tab-profiles");
    app.click("profile-use-0");
    assert!(app.shown("dialog"));
    app.keys("escape");
    assert_eq!(names(&mut app), ("Copy".into(), "SALES".into()));
    app.click("tab-profiles");
    app.click("profile-use-0");
    app.click("keep-changes");
    assert_eq!(names(&mut app), ("Default".into(), "HR".into()));
    app.click("tab-export");
    app.write("ex.owners", "LOST");
    app.click("tab-profiles");
    app.click("profile-use-1");
    app.click("discard-changes");
    assert_eq!(names(&mut app), ("Copy".into(), "SALES".into()));
    app.click("tab-profiles");
    app.click("profile-use-0");
    assert_eq!(names(&mut app), ("Default".into(), "HR".into()));
    app.click("profile-rename-0");
    app.write("profile.name", "Office");
    app.click("profile-save");
    let paths = AppPaths::in_folder(app.dir.path().join("data"));
    assert_eq!(storage::load(&paths).0.current().name, "Office");
    app.click("tab-export");
    app.write("ex.owners", "KEPT");
    app.click("tab-profiles");
    app.click("profile-delete-1");
    app.click("delete-profile");
    assert_eq!(names(&mut app), ("Office".into(), "KEPT".into()));
    assert_eq!(storage::load(&paths).0.list().len(), 1);
}

/**
 * A new profile can start from any profile, not only from the one in use.
 */
#[gpui::test]
fn new_profile_copies_the_chosen_one(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.type_passwords();
    app.click("save-connections");
    app.click("tab-profiles");
    app.click("profile-new");
    app.write("profile.name", "Empty");
    app.click("profile-save");
    app.click("tab-profiles");
    app.resize(560., 680.);
    app.click("profile-new");
    app.write("profile.name", "Third");
    assert!(!app.shown("profile-from"));
    app.click("profile-copy");
    app.click("profile-from");
    assert!(app.shown("profile-from-1"));
    app.click("profile-from-0");
    assert!(app.shown("dialog") && !app.shown("profile-from-0"));
    app.click("profile-save");
    let copied = app.shell.read_with(app.cx, |shell, cx| {
        let password = shell.password(1, cx).map(|password| password.expose().to_string());
        (shell.profiles.current().name.clone(), password, shell.settings.export.owners.clone())
    });
    assert_eq!(copied, ("Third".into(), Some("Secret#1".into()), "HR".into()));
    app.read(|shell| {
        let list = shell.profiles.list();
        assert!(list.len() == 3 && list[0].settings == list[2].settings && list[0].passwords == list[2].passwords);
    });
}

/**
 * Reset asks first, empties only the chosen profile, and leaves nothing of it in the backup file.
 */
#[gpui::test]
fn reset_empties_only_the_chosen_profile(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.type_passwords();
    app.click("save-connections");
    app.click("tab-profiles");
    app.click("profile-new");
    app.write("profile.name", "Copy");
    app.click("profile-copy");
    app.click("profile-save");
    let before = app.read(|shell| shell.profiles.clone());
    app.click("tab-profiles");
    app.click("profile-reset-0");
    app.keys("escape");
    assert!(app.read(|shell| shell.profiles == before), "reset did not ask first");
    app.click("profile-reset-0");
    app.click("reset-profile");
    app.read(|shell| {
        let list = shell.profiles.list();
        assert!(list[1] == before.list()[1] && shell.settings.export.owners == "HR", "another profile changed");
        assert_eq!((list[0].name.as_str(), list[0].passwords.get(1)), ("Default", None));
        assert_eq!(list[0].settings, Settings { tools: before.list()[0].settings.tools.clone(), ..Default::default() });
    });
    app.click("profile-reset-1");
    app.click("reset-profile");
    assert!(app.read(|shell| shell.settings.export.owners.is_empty() && shell.settings.tools.imp.is_some()));
    let now = app.read(|shell| shell.profiles.clone());
    for name in ["oraflow.dat", "oraflow.bak"] {
        fs::copy(app.dir.path().join("data").join(name), app.dir.path().join("oraflow.dat")).unwrap();
        assert!(storage::load(&AppPaths::in_folder(app.dir.path().to_path_buf())).0 == now, "{name} has old values");
    }
}

/**
 * Tab goes round inside the dialog, and Escape closes it.
 */
#[gpui::test]
fn keyboard_stays_in_the_dialog(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.click("tab-tasks");
    app.click("add-task");
    app.cx.simulate_input("Name");
    for _ in 0..20 {
        app.keys("tab");
        app.keys("space");
        assert!(app.read(|shell| shell.dialog.is_some()) || app.shown("add-task"));
        if !app.shown("dialog") {
            break;
        }
    }
    assert_eq!(app.read(|shell| shell.settings.tasks.len()), 0);
    app.click("add-task");
    app.keys("escape");
    assert!(!app.shown("dialog"));
}

/**
 * Each account shows its own test result until it is edited.
 */
#[gpui::test]
fn connection_test_reports_and_an_edit_clears_it(cx: &mut TestAppContext) {
    use oraflow::ui::Check;
    let mut app = open("admin=denied", cx, |settings| settings.export_uses_import_connection = true);
    app.click("tab-connections");
    for id in ["pw.admin", "pw.import"] {
        app.write(id, "Secret#1");
    }
    assert!(!app.shown("pw.export"));
    for id in ["test-admin", "test-import", "test-export"] {
        app.click(id);
    }
    app.wait("test results", |shell| shell.tests.iter().all(|test| !matches!(test, Check::Running)));
    let good = app.read(|shell| shell.tests.clone().map(|test| matches!(test, Check::Good(_))));
    assert_eq!(good, [false, true, true]);
    assert!(app.read(|shell| matches!(&shell.tests[0], Check::Bad(text) if !text.contains("Secret#1"))));
    app.write("import.host", "other");
    assert!(app.read(|shell| matches!(shell.tests[1], Check::None)));
}

/**
 * A long name or path takes more lines, while the state and the buttons keep their size and row.
 */
#[gpui::test]
fn long_task_text_does_not_move_the_buttons(cx: &mut TestAppContext) {
    let mut app = open("", cx, |settings| {
        let long = "very_long_name_without_any_space_".repeat(4);
        for (name, source) in [
            ("Short".to_string(), SqlSource::Inline("SELECT 1 FROM dual;".into())),
            ("Reset the password of every user ".repeat(5), SqlSource::Inline("SELECT 1 FROM dual;".into())),
            (long.clone(), SqlSource::File(format!("C:\\{long}\\{long}.sql").into())),
        ] {
            settings.tasks.push(SqlTask { name, source, enabled: true, stop_on_failure: true });
        }
    });
    app.resize(560., 1200.);
    app.click("tab-tasks");
    let rows = [
        ["task-state-0", "task-up-0", "task-down-0", "task-flip-0", "task-edit-0", "task-delete-0"],
        ["task-state-1", "task-up-1", "task-down-1", "task-flip-1", "task-edit-1", "task-delete-1"],
        ["task-state-2", "task-up-2", "task-down-2", "task-flip-2", "task-edit-2", "task-delete-2"],
    ];
    let first = rows[0].map(|id| app.cx.debug_bounds(id).unwrap());
    for ids in rows {
        let bounds = ids.map(|id| app.cx.debug_bounds(id).unwrap());
        for (at, (now, usual)) in bounds.iter().zip(&first).enumerate() {
            assert_eq!((now.left(), now.size), (usual.left(), usual.size), "{}", ids[at]);
        }
        assert!(bounds[1..].iter().all(|button| button.top() == bounds[1].top()), "{ids:?}");
        assert!(bounds[0].right() < bounds[1].left() && bounds[5].right() <= px(552.), "{ids:?}");
    }
}

/**
 * Offer version 99.0.0 to the window, with a program file that it may replace. Returns that file.
 */
fn offer_update(app: &mut App) -> PathBuf {
    let name = "oraflow-v99.0.0-windows-x64";
    let source = app.dir.path().join("release");
    fs::create_dir_all(source.join(name)).unwrap();
    fs::write(source.join(name).join("oraflow.exe"), "MZ new").unwrap();
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
    let made = std::process::Command::new(tar).args(["-a", "-cf", "a.zip", name]).current_dir(&source).status();
    assert!(made.unwrap().success());
    let zip = fs::read(source.join("a.zip")).unwrap();
    let answer = format!(
        r###"{{"tag_name":"v99.0.0","body":"## Fixes\r\n\r\n- **Import:** faster{}","assets":[{{"name":"{name}.zip",
        "size":{},"digest":"sha256:{}",
        "browser_download_url":"https://github.com/hellojahid3/oraflow/releases/download/v99.0.0/{name}.zip"}}]}}"###,
        "\\r\\n- A change with a line about it".repeat(60),
        zip.len(),
        sha256(&zip).unwrap()
    );
    let exe = app.dir.path().join("oraflow.exe");
    fs::write(&exe, "old").unwrap();
    let fetch = move |url: &str, _: usize, progress: &mut dyn FnMut(usize) -> bool| {
        if url.starts_with("https://api.github.com/") {
            return Ok(answer.clone().into_bytes());
        }
        anyhow::ensure!(progress(zip.len()), "Cancelled.");
        Ok(zip.clone())
    };
    let updater = Updater { fetch: std::sync::Arc::new(fetch), exe: exe.clone(), start: |_| Ok(()) };
    app.shell.update(app.cx, |shell, cx| {
        shell.updater = updater;
        shell.check_for_update(false, cx);
    });
    app.wait("update", |shell| matches!(shell.update, Update::Available(_)));
    exe
}

/**
 * One click downloads, installs and restarts when nothing on the screens would be lost.
 */
#[gpui::test]
fn one_click_installs_an_update(cx: &mut TestAppContext) {
    let mut app = open("", cx, |settings| settings.import.dump.clear());
    assert!(!app.shown("update-dot"));
    let exe = offer_update(&mut app);
    app.resize(560., 680.);
    let bounds = ["update-later", "update-news", "update-start"].map(|id| app.cx.debug_bounds(id).unwrap());
    assert!(bounds.iter().all(|button| button.top() == bounds[0].top() && button.right() <= px(552.)));
    app.click("update-later");
    assert!(!app.shown("update-bar") && app.shown("update-dot"));
    app.click("tab-settings");
    let bounds = ["update-news", "update-start"].map(|id| app.cx.debug_bounds(id).unwrap());
    assert!(bounds[0].top() == bounds[1].top() && bounds[0].right() < bounds[1].left());
    assert!(bounds[1].right() <= px(552.) && !app.shown("dialog"));
    app.click("update-news");
    assert!(app.shown("dialog"));
    let (dialog, close) = ["dialog", "close-news"].map(|id| app.cx.debug_bounds(id).unwrap()).into();
    assert!(close.bottom() <= dialog.bottom() && dialog.bottom() <= px(680.) && dialog.size.height > px(400.));
    app.click("close-news");
    assert!(!app.shown("dialog"));
    app.click("update-start");
    app.wait("restart", |shell| matches!(shell.update, Update::None));
    assert_eq!(fs::read_to_string(exe).unwrap(), "MZ new");
}

/**
 * Unsaved changes hold the restart back until the user has decided about them.
 */
#[gpui::test]
fn an_update_never_drops_unsaved_changes(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    let exe = offer_update(&mut app);
    app.click("tab-export");
    app.write("ex.owners", "SALES");
    app.click("update-start");
    app.wait("download", |shell| matches!(shell.update, Update::Ready(..)));
    assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
    app.click("update-restart");
    app.click("dialog-cancel");
    assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
    app.click("update-restart");
    app.click("keep-changes");
    assert_eq!(fs::read_to_string(&exe).unwrap(), "MZ new");
    assert_eq!(app.read(|shell| shell.profiles.current().settings.export.owners.clone()), "SALES");
}

/**
 * An update waits for a run to end. The app does not restart in the middle of an import.
 */
#[gpui::test]
fn an_update_waits_for_the_run(cx: &mut TestAppContext) {
    let mut app = open("exists=HR\ntool=hang", cx, |_| {});
    let exe = offer_update(&mut app);
    app.type_passwords();
    app.click("tab-import");
    app.click("run-import");
    app.click("start-run");
    app.click("update-start");
    app.wait("download", |shell| matches!(shell.update, Update::Ready(..)));
    assert!(app.read(|shell| shell.running().is_some()));
    app.click("update-restart");
    assert!(!app.shown("dialog"));
    assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
    app.shell.update(app.cx, |shell, _| shell.stop_run());
    app.finish();
}

/**
 * Without a connection the check at the start stays silent, and the button says what is wrong.
 */
#[gpui::test]
fn a_failed_check_is_shown_only_when_asked(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    app.shell.update(app.cx, |shell, cx| {
        shell.updater.fetch = std::sync::Arc::new(|_, _, _| anyhow::bail!("Cannot reach the server."));
        shell.check_for_update(false, cx);
    });
    app.wait("answer", |shell| matches!(shell.update, Update::None));
    assert!(!app.shown("toast") && !app.shown("update-dot"));
    app.click("tab-settings");
    app.click("check-update");
    app.wait("answer", |shell| matches!(shell.update, Update::None));
    assert!(app.shown("toast") && !app.shown("update-dot"));
}

/**
 * A changed download is refused. The bar says so, and its Details button opens the reason.
 */
#[gpui::test]
fn a_changed_download_is_not_installed(cx: &mut TestAppContext) {
    let mut app = open("", cx, |_| {});
    let exe = offer_update(&mut app);
    app.shell.update(app.cx, |shell, _| shell.updater.fetch = std::sync::Arc::new(|_, _, _| Ok(b"PK other".to_vec())));
    app.click("update-start");
    app.wait("refusal", |shell| matches!(shell.update, Update::Failed(..)));
    assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
    app.click("update-more");
    assert!(app.shown("update-again") && !app.shown("update-bar"));
}

/**
 * Saving keeps the options but not the dump file. The file stays on the screen, and an update waits because of it.
 */
#[gpui::test]
fn the_dump_file_is_not_saved(cx: &mut TestAppContext) {
    let mut app = open("exists=HR", cx, |_| {});
    app.click("advanced-import");
    app.write("im.from", "SALES");
    app.click("save-options");
    assert!(app.read(|shell| shell.settings.import.dump.ends_with("a.dmp")), "the file must stay on the screen");
    assert!(app.read(|shell| shell.profiles.current().settings.import.dump.is_empty()));
    let saved = storage::load(&AppPaths::in_folder(app.dir.path().join("data"))).0;
    let form = &saved.current().settings.import;
    assert_eq!((form.dump.as_str(), form.from_user.as_str()), ("", "SALES"));
    let exe = offer_update(&mut app);
    app.click("update-start");
    app.wait("download", |shell| matches!(shell.update, Update::Ready(..)));
    assert_eq!(fs::read_to_string(exe).unwrap(), "old");
}

/**
 * After a failed task the SQL can be corrected on its tab, and Retry finishes the run without importing again.
 */
#[gpui::test]
fn a_failed_run_can_be_retried(cx: &mut TestAppContext) {
    let mut app = open("exists=HR", cx, |settings| {
        settings.tasks.push(SqlTask {
            name: "Reset".into(),
            source: SqlSource::Inline("TASK_FAIL;".into()),
            enabled: true,
            stop_on_failure: true,
        });
    });
    app.type_passwords();
    app.click("tab-import");
    app.click("run-import");
    app.click("accept-tasks");
    app.click("start-run");
    assert_eq!(app.finish(), End::Failed);
    app.shell.update(app.cx, |shell, _| shell.settings.tasks[0].source = SqlSource::Inline("TASK_2;".into()));
    app.click("retry-run");
    app.click("accept-tasks");
    app.click("start-run");
    assert_eq!(app.finish(), End::Success);
    assert!(!app.shown("retry-run"));
    let calls = app.calls();
    assert!(calls.contains("TASK_2") && calls.matches("Import args").count() == 1, "{calls}");
}

/**
 * A retried export gets a new file name, because the failed one left its file behind.
 */
#[gpui::test]
fn a_failed_export_is_retried_into_a_new_file(cx: &mut TestAppContext) {
    let mut app = open("exists=HR\ntool=fail", cx, |_| {});
    app.type_passwords();
    app.click("tab-export");
    app.click("run-export");
    app.click("start-run");
    assert_eq!(app.finish(), End::Failed);
    fs::write(app.dir.path().join("mock.txt"), "exists=HR").unwrap();
    app.click("retry-run");
    app.click("start-run");
    assert!(matches!(app.finish(), End::Success | End::Warning));
    let dump = app.read(|shell| shell.run.as_ref().unwrap().result.as_ref().unwrap().dump.clone());
    assert!(dump[0].display().to_string().ends_with("_retry1.dmp"), "{dump:?}");
}
