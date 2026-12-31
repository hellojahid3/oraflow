mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use oraflow::model::{Mode, Settings, SqlSource, SqlTask, Strategy};
use oraflow::secret::Secret;
use oraflow::storage::AppPaths;
use oraflow::workflow::{
    self, Confirmation, End, Event, Job, Kind, Passwords, Resume, RunResult, Status, export, import,
};

const PASSWORDS: [&str; 4] = ["AdminPw#1", "ImportPw#2", "ExportPw#3", "NewPw#4"];

struct Bench {
    dir: tempfile::TempDir,
    settings: Settings,
    low_space: u64,
    confirm: bool,
    resume: Resume,
}

struct Report {
    result: RunResult,
    steps: Vec<Status>,
    output: String,
    log: String,
    calls: String,
}

impl Bench {
    /**
     * Mock tools with these options, and settings that use them.
     */
    fn new(options: &str) -> Self {
        let (dir, settings) = common::mock_tools(options);
        Self { dir, settings, low_space: 0, confirm: true, resume: Resume::default() }
    }

    /**
     * Choose drop and recreate for HR_TEST.
     */
    fn recreate(mut self) -> Self {
        let form = &mut self.settings.import;
        form.strategy = Strategy::DropRecreate;
        form.to_user = "HR_TEST".into();
        form.kill_sessions = true;
        form.grant_roles = true;
        form.roles = "CONNECT".into();
        self
    }

    /**
     * Add an inline SQL task.
     */
    fn task(mut self, sql: &str, stop_on_failure: bool) -> Self {
        self.settings.tasks.push(SqlTask {
            name: format!("task {}", self.settings.tasks.len() + 1),
            source: SqlSource::Inline(sql.into()),
            enabled: true,
            stop_on_failure,
        });
        self
    }

    /**
     * Get ready to retry a failed run with these mock options, and forget the recorded calls.
     */
    fn retry(&mut self, failed: &Report, options: &str) {
        let (settings, resume) = import::resume(&self.settings, &self.resume, &failed.result, &self.settings).unwrap();
        (self.settings, self.resume) = (settings, resume);
        fs::write(self.dir.path().join("mock.txt"), options).unwrap();
        fs::remove_file(self.dir.path().join("calls.txt")).unwrap();
    }

    /**
     * The dump file an export writes.
     */
    fn output(&self) -> PathBuf {
        PathBuf::from(&self.settings.export.path)
    }

    /**
     * The folder for settings and logs.
     */
    fn paths(&self) -> AppPaths {
        AppPaths::in_folder(self.dir.path().join("data"))
    }

    /**
     * Run to the end.
     */
    fn run(&self, kind: Kind) -> Report {
        self.run_and_cancel(kind, None)
    }

    /**
     * Run to the end. `cancel_at` cancels when that text is printed.
     */
    fn run_and_cancel(&self, kind: Kind, cancel_at: Option<&str>) -> Report {
        self.run_confirmed(kind, self.confirmation(kind), cancel_at)
    }

    /**
     * What the user would confirm for this run.
     */
    fn confirmation(&self, kind: Kind) -> Confirmation {
        if self.confirm && kind == Kind::Import {
            import::required_confirmation(&self.settings, self.resume.from)
        } else {
            Confirmation::default()
        }
    }

    /**
     * Run with a given confirmation. `cancel_at` cancels when that text is printed.
     */
    fn run_confirmed(&self, kind: Kind, confirmation: Confirmation, cancel_at: Option<&str>) -> Report {
        let [admin, import, export, new_user] = PASSWORDS.map(|text| Some(Secret::new(text)));
        let job = Job {
            settings: self.settings.clone(),
            passwords: Passwords { admin, import, export, new_user },
            confirmation,
            resume: self.resume.clone(),
            paths: self.paths(),
            low_space: self.low_space,
        };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        thread::spawn(move || workflow::run(kind, job, tx, flag));
        let mut steps = vec![Status::Pending; workflow::plan(kind, &self.settings, self.resume.from).len()];
        let mut output = String::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(40)).expect("the run hangs") {
                Event::Step(index, status) => steps[index] = status,
                Event::Line(line) => {
                    if cancel_at.is_some_and(|text| line.contains(text)) {
                        cancel.store(true, Ordering::SeqCst);
                    }
                    output += &(line + "\n");
                }
                Event::Finished(result) => {
                    let log = result.log.as_ref().map(|path| fs::read_to_string(path).unwrap());
                    let calls = fs::read_to_string(self.dir.path().join("calls.txt")).unwrap_or_default();
                    let report = Report { result, steps, output, log: log.unwrap_or_default(), calls };
                    report.has_no_password();
                    return report;
                }
            }
        }
    }
}

impl Report {
    /**
     * No password may appear anywhere but in CREATE USER, which the mock records from stdin.
     */
    fn has_no_password(&self) {
        let calls: String = self.calls.lines().filter(|line| !line.contains("CREATE USER")).collect();
        for password in PASSWORDS {
            for text in [&self.output, &self.log, &self.result.message, &calls] {
                assert!(!text.contains(password), "password leaked: {text}");
            }
        }
    }

    /**
     * The run must have ended this way.
     */
    fn ended(&self, end: End) {
        assert_eq!(self.result.end, end, "{:?}\n{}", self.result, self.output);
    }

    /**
     * The words must appear in the recorded calls in this order.
     */
    fn order(&self, words: &[&str]) {
        let mut from = 0;
        for word in words {
            let at = self.calls[from..].find(word);
            from += at.unwrap_or_else(|| panic!("{word} is missing or out of order:\n{}", self.calls));
        }
    }
}

/**
 * A plain import runs no SQL that changes users.
 */
#[test]
fn simple_import_changes_no_user() {
    let report = Bench::new("exists=HR").run(Kind::Import);
    report.ended(End::Success);
    assert!(report.calls.contains("FROMUSER=HR") && report.calls.contains("TOUSER=HR"));
    assert!(!report.calls.contains("sql: "));
    assert!(report.steps.iter().any(|status| matches!(status, Status::Skipped(_))));
    assert!(report.steps.iter().all(|status| !matches!(status, Status::Pending | Status::Running)));
}

/**
 * User setup, import and SQL task run in order, and the task's text and results stay private.
 */
#[test]
fn drop_and_recreate_runs_in_order() {
    let bench = Bench::new("exists=HR_TEST\nname=Role CONNECT\necho").recreate().task("TASK_SECRET pin;", true);
    let report = bench.run(Kind::Import);
    report.ended(End::Success);
    report.order(&[
        "KILL SESSION",
        "DROP USER \"HR_TEST\"",
        "CREATE USER",
        "GRANT ",
        "Import args",
        "CURRENT_SCHEMA = \"HR_TEST\";",
        "TASK_SECRET",
    ]);
    assert!(report.calls.contains("Import args: PARFILE=run.par"));
    assert_eq!(report.calls.matches("sqlplus args: -S /nolog").count(), 1);
    assert!(report.calls.contains("sqlplus args: -R 3 -S /nolog"));
    assert!(report.output.contains("1 row updated."));
    for private in ["TASK_SECRET", "private row value"] {
        assert!(!report.output.contains(private) && !report.log.contains(private));
    }
    let left = fs::read_dir(bench.paths().logs()).unwrap().count();
    assert_eq!(left, 1, "only the log stays, not the parameter file");
}

/**
 * A retry after a failed SQL task runs only that task and the ones after it. The import is not repeated.
 */
#[test]
fn retry_goes_on_at_the_failed_task() {
    let options = "exists=HR_TEST\nname=Role CONNECT";
    let mut bench = Bench::new(options).recreate().task("TASK_1;", true).task("TASK_FAIL;", true).task("TASK_3;", true);
    let failed = bench.run(Kind::Import);
    failed.ended(End::Failed);
    assert_eq!(failed.result.failed_step, Some("Post-import SQL"));
    bench.settings.tasks[1].source = SqlSource::Inline("TASK_2;".into());
    bench.retry(&failed, &format!("{options}\nadmin=denied"));
    let denied = bench.run(Kind::Import);
    assert_eq!(denied.result.failed_step, Some("Test admin connection"));
    bench.retry(&denied, options);
    assert!(import::required_confirmation(&bench.settings, bench.resume.from).risks.is_empty());
    let report = bench.run(Kind::Import);
    report.ended(End::Success);
    report.order(&["TASK_2", "TASK_3"]);
    for done in ["KILL SESSION", "DROP USER", "CREATE USER", "GRANT ", "Import args", "TASK_1"] {
        assert!(!report.calls.contains(done), "{done} ran again:\n{}", report.calls);
    }
}

/**
 * A failed import starts over when it recreates its user. Otherwise it goes on, and what is left there is a risk.
 */
#[test]
fn retry_of_a_failed_import() {
    let mut fresh = Bench::new("exists=HR_TEST\nname=Role CONNECT\ntool=fail").recreate();
    let failed = fresh.run(Kind::Import);
    assert_eq!(failed.result.failed_step, Some("Import dump"));
    fresh.retry(&failed, "exists=HR_TEST\nname=Role CONNECT");
    let report = fresh.run(Kind::Import);
    report.ended(End::Success);
    report.order(&["DROP USER", "CREATE USER", "Import args"]);

    let mut kept = Bench::new("exists=HR\ntool=fail");
    let failed = kept.run(Kind::Import);
    kept.settings.tasks = Bench::new("").task("TASK_1;", true).settings.tasks;
    assert!(import::required_confirmation(&kept.settings, Some("Verify target schema")).tasks.is_empty());
    kept.settings.tasks.clear();
    kept.retry(&failed, "exists=HR");
    let confirmation = kept.confirmation(Kind::Import);
    assert!(confirmation.risks[0].starts_with("Retry: "));
    kept.run_confirmed(Kind::Import, Confirmation::default(), None).ended(End::Failed);
    kept.run(Kind::Import).ended(End::Success);

    let mut other = kept.settings.clone();
    other.import.from_user = "SALES".into();
    assert!(import::resume(&kept.settings, &kept.resume, &failed.result, &other).is_err());
}

/**
 * When a retry has to create the user, the user must be gone. After that step it must exist.
 */
#[test]
fn retry_knows_whether_the_user_exists() {
    let names = "\nname=Role CONNECT";
    for (from, exists, end) in [
        ("Create user", "", End::Success),
        ("Create user", "exists=HR_TEST", End::Failed),
        ("Grant roles", "exists=HR_TEST", End::Success),
        ("Grant roles", "", End::Failed),
    ] {
        let mut bench = Bench::new(&format!("{exists}{names}")).recreate();
        bench.resume.from = Some(from);
        let report = bench.run(Kind::Import);
        report.ended(end);
        assert!(!report.calls.contains("DROP USER"));
        assert_eq!(report.calls.contains("CREATE USER"), from == "Create user" && end == End::Success);
    }
}

/**
 * A task works in the schema that was imported. A full import has no single schema, so nothing is set.
 */
#[test]
fn tasks_run_in_the_target_schema() {
    let mut bench = Bench::new("exists=HR").task("TASK_1;", true);
    let one = bench.run(Kind::Import);
    one.ended(End::Success);
    one.order(&["CURRENT_SCHEMA = \"HR\";", "TASK_1"]);
    bench.settings.import.mode = Mode::Full;
    let full = bench.run(Kind::Import);
    assert!(full.calls.contains("TASK_1") && full.calls.matches("CURRENT_SCHEMA").count() <= 1, "{}", full.calls);
}

/**
 * The workflow itself refuses risky changes and SQL tasks that were not confirmed.
 */
#[test]
fn nothing_runs_without_confirmation() {
    let risky = Bench { confirm: false, ..Bench::new("exists=HR_TEST").recreate() };
    let task = Bench { confirm: false, ..Bench::new("exists=HR").task("TASK_1;", true) };
    for bench in [risky, task] {
        let report = bench.run(Kind::Import);
        report.ended(End::Failed);
        assert_eq!(report.result.failed_step, Some("Validate configuration"));
        assert!(report.calls.is_empty(), "{}", report.calls);
    }
}

/**
 * A SQL file changed after the confirmation, or a `login.sql` beside it, stops the run.
 */
#[test]
fn a_sql_file_runs_only_as_confirmed_and_without_login_sql() {
    let mut bench = Bench::new("exists=HR").task("", true);
    let folder = bench.dir.path().join("sql");
    let file = folder.join("post.sql");
    fs::create_dir(&folder).unwrap();
    fs::write(&file, "TASK_1;").unwrap();
    bench.settings.tasks[0].source = SqlSource::File(file.clone());
    let report = bench.run(Kind::Import);
    report.ended(End::Success);
    assert!(report.calls.contains("sql: TASK_1;"));

    fs::remove_file(bench.dir.path().join("calls.txt")).unwrap();
    let confirmed = bench.confirmation(Kind::Import);
    fs::write(&file, "TASK_2;").unwrap();
    let report = bench.run_confirmed(Kind::Import, confirmed, None);
    report.ended(End::Failed);
    assert!(report.result.message.contains("changed after you confirmed") && report.calls.is_empty());

    fs::write(folder.join("login.sql"), "TASK_3;").unwrap();
    let report = bench.run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.result.message.contains("login.sql") && report.calls.is_empty(), "{}", report.result.message);
}

/**
 * A wrong database, role, user or logon is found while nothing has changed yet.
 */
#[test]
fn problems_are_found_before_anything_is_dropped() {
    for (options, part) in [
        ("exists=HR_TEST\nname=Role CONNECT\nadmin=other", "different databases"),
        ("exists=HR_TEST", "Role CONNECT does not exist"),
        ("name=Role CONNECT", "HR_TEST does not exist"),
        ("exists=HR_TEST\nadmin=denied", "ORA-01017"),
        ("exists=HR_TEST\nuser=denied", "ORA-01017"),
        ("exists=HR_TEST\nsqlplus=blocked", "SP2-1503"),
        (
            "exists=HR_TEST\nsilent",
            "SQL*Plus said: ERROR: ORA-28002: the password will expire within 7 days Connected.",
        ),
        ("exists=HR_TEST\nname=Role CONNECT\nrole=none", "IMP_FULL_DATABASE"),
    ] {
        let report = Bench::new(options).recreate().run(Kind::Import);
        report.ended(End::Failed);
        assert!(report.result.message.contains(part), "{part}: {}", report.result.message);
        assert!(!report.calls.contains("sql: "), "{}", report.calls);
        assert!(!report.result.next.is_empty());
    }
}

/**
 * Oracle's own accounts are never changed, whether the app or the database knows them.
 */
#[test]
fn system_accounts_and_existing_users_are_protected() {
    let mut bench = Bench::new("exists=SYSTEM").recreate();
    bench.settings.import.to_user = "system".into();
    let report = bench.run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.calls.is_empty());

    let report = Bench::new("exists=HR_TEST\nname=Role CONNECT\nsystem=HR_TEST").recreate().run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.result.message.contains("system account") && !report.calls.contains("sql: "));

    let mut bench = Bench::new("exists=HR_TEST\nname=Role CONNECT").recreate();
    bench.settings.import.strategy = Strategy::CreateNew;
    let report = bench.run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.result.message.contains("already exists") && !report.calls.contains("sql: "));
}

/**
 * Warnings, failures and cancelling each end the import in their own way.
 */
#[test]
fn import_warning_failure_and_cancel() {
    let warned = Bench::new("exists=HR\ntool=warn").run(Kind::Import);
    warned.ended(End::Warning);
    assert!(warned.result.message.contains("IMP-00041"));

    let failed = Bench::new("exists=HR\ntool=fail").task("TASK_1;", true).run(Kind::Import);
    failed.ended(End::Failed);
    assert_eq!(failed.result.failed_step, Some("Import dump"));
    assert!(!failed.calls.contains("TASK_1"));

    let cancelled = Bench::new("exists=HR\ntool=hang").run_and_cancel(Kind::Import, Some("working"));
    cancelled.ended(End::Cancelled);
    assert!(cancelled.steps.contains(&Status::Cancelled));
}

/**
 * A failed task stops the rest only when it is set to.
 */
#[test]
fn failed_sql_task_stops_or_continues() {
    let stop = Bench::new("exists=HR").task("TASK_FAIL;", true).task("TASK_2;", true).run(Kind::Import);
    stop.ended(End::Failed);
    assert!(!stop.calls.contains("TASK_2"));
    let go_on = Bench::new("exists=HR").task("TASK_FAIL;", false).task("TASK_2;", true).run(Kind::Import);
    go_on.ended(End::Warning);
    assert!(go_on.calls.contains("TASK_2"));
    let unfinished = Bench::new("exists=HR").task("TASK_UNFINISHED", true).run(Kind::Import);
    unfinished.ended(End::Failed);
}

/**
 * Data Pump files are refused, and a split dump without FILESIZE gives a warning.
 */
#[test]
fn data_pump_files_and_missing_split_size_are_reported() {
    let bench = Bench::new("exists=HR");
    fs::write(&bench.settings.import.dump, "xx SYS_EXPORT_SCHEMA_01 xx").unwrap();
    let report = bench.run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.result.message.contains("Data Pump") && !report.calls.contains("Import args"));

    let mut bench = Bench::new("exists=HR");
    fs::write(bench.dir.path().join("a_02.dmp"), "x").unwrap();
    bench.run(Kind::Import).ended(End::Warning);
    bench.settings.import.extra = "FILESIZE=2GB".into();
    let report = bench.run(Kind::Import);
    report.ended(End::Success);
    assert!(report.calls.contains("a_02.dmp"));
}

/**
 * Every run has its own log, and a second run is refused.
 */
#[test]
fn only_one_run_at_a_time_and_logs_are_kept() {
    let bench = Bench::new("exists=HR");
    bench.run(Kind::Import).ended(End::Success);
    bench.run(Kind::Import).ended(End::Success);
    assert_eq!(fs::read_dir(bench.paths().logs()).unwrap().count(), 2);
    let lock = fs::File::options().write(true).open(bench.paths().root.join("run.lock")).unwrap();
    lock.try_lock().unwrap();
    let report = bench.run(Kind::Import);
    report.ended(End::Failed);
    assert!(report.result.message.contains("Only one"));
}

/**
 * An export works with its own logon and with the import logon, also when split.
 */
#[test]
fn export_success_and_shared_connection() {
    let mut bench = Bench::new("exists=HR\necho");
    let report = bench.run(Kind::Export);
    report.ended(End::Success);
    assert_eq!(report.result.dump, [bench.output()]);
    assert!(report.calls.contains("OWNER=(HR)") && !report.calls.contains("sql: "));

    bench.settings.export_uses_import_connection = true;
    bench.settings.export.path = bench.dir.path().join("out/y.dmp").display().to_string();
    bench.settings.export.file_size = "2GB".into();
    let report = bench.run(Kind::Export);
    report.ended(End::Success);
    assert_eq!(report.result.dump.len(), 2);
}

/**
 * An existing file stays as it is.
 */
#[test]
fn export_never_overwrites_a_file() {
    let bench = Bench::new("exists=HR");
    fs::write(bench.output(), "keep me").unwrap();
    let report = bench.run(Kind::Export);
    report.ended(End::Failed);
    assert!(report.result.message.contains("already exists") && report.result.incomplete.is_empty());
    assert_eq!(fs::read_to_string(bench.output()).unwrap(), "keep me");
    assert!(!report.calls.contains("Export args"));
}

/**
 * A missing or read-only folder fails, and little free space warns.
 *
 * Writing is denied with icacls, because Windows ignores the read-only flag on folders.
 */
#[test]
fn export_folder_problems_and_low_space() {
    let mut bench = Bench::new("exists=HR");
    bench.settings.export.path = bench.dir.path().join("missing/x.dmp").display().to_string();
    bench.run(Kind::Export).ended(End::Failed);

    let bench = Bench::new("exists=HR");
    let folder = bench.output().parent().unwrap().to_path_buf();
    let acl = |args: &[&str]| {
        assert!(std::process::Command::new("icacls").arg(&folder).args(args).output().unwrap().status.success());
    };
    acl(&["/deny", "*S-1-1-0:(WD)"]);
    let report = bench.run(Kind::Export);
    acl(&["/remove:d", "*S-1-1-0"]);
    report.ended(End::Failed);
    assert!(report.result.message.contains("Cannot write"), "{}", report.result.message);

    let bench = Bench { low_space: u64::MAX, ..Bench::new("exists=HR") };
    let report = bench.run(Kind::Export);
    report.ended(End::Warning);
    assert!(report.result.message.contains("may not fit"));
}

/**
 * Only files with data are kept as incomplete, and only they are deleted.
 */
#[test]
fn incomplete_export_is_marked_and_can_be_deleted() {
    let bench = Bench::new("exists=HR\ntool=hang");
    let other = bench.dir.path().join("out/other.dmp");
    fs::write(&other, "mine").unwrap();
    let report = bench.run_and_cancel(Kind::Export, Some("working"));
    report.ended(End::Cancelled);
    assert_eq!(report.result.incomplete, [bench.output()]);
    export::delete_incomplete(&report.result.incomplete).unwrap();
    assert!(!bench.output().exists() && other.exists());

    let failed = Bench::new("exists=HR\ntool=fail").run(Kind::Export);
    failed.ended(End::Failed);
    assert_eq!(failed.result.incomplete.len(), 1);
    assert!(failed.result.next.contains("undo"));

    let denied = Bench::new("exists=HR\nuser=denied");
    let report = denied.run(Kind::Export);
    report.ended(End::Failed);
    assert!(report.result.incomplete.is_empty() && !denied.output().exists());
}

/**
 * A missing file, a missing role and skipped tables are reported, and table options are passed on.
 */
#[test]
fn export_checks_and_warnings() {
    let empty = Bench::new("exists=HR\ntool=nofile").run(Kind::Export);
    empty.ended(End::Failed);
    assert_eq!(empty.result.failed_step, Some("Verify dump file"));

    let skipped = Bench::new("exists=HR\nEMPTY=HR.AUDIT_TMP\nversion=19.0.0.0.0").run(Kind::Export);
    skipped.ended(End::Warning);
    assert!(skipped.result.message.contains("HR.AUDIT_TMP") && skipped.result.message.contains("19.0.0.0.0"));

    let role = Bench::new("exists=HR\nrole=none").run(Kind::Export);
    role.ended(End::Failed);
    assert!(role.result.message.contains("EXP_FULL_DATABASE"));

    let mut bench = Bench::new("exists=HR\nTABLE=HR.EMP");
    bench.settings.export.mode = Mode::Tables;
    bench.settings.export.tables = "HR.EMP".into();
    bench.settings.export.query = "WHERE id > 5".into();
    let report = bench.run(Kind::Export);
    report.ended(End::Success);
    assert!(report.calls.contains("TABLES=(HR.EMP)") && report.calls.contains("QUERY=\"WHERE id > 5\""));
}
