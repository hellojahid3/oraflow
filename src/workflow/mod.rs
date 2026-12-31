pub mod export;
pub mod import;

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use chrono::Local;

use crate::model::{Settings, SqlTask};
use crate::oracle::{self, SqlOutcome, Tool, Verdict};
use crate::process;
use crate::redact::clean_line;
use crate::secret::Secret;
use crate::storage::AppPaths;

pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
pub const LOW_SPACE: u64 = 5 * 1024 * 1024 * 1024;

pub const CONFIGURATION: &str = "Validate configuration";
pub const TOOLS: &str = "Validate Oracle tools";
pub const COMPLETE: &str = "Complete";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Import,
    Export,
}

impl Kind {
    /**
     * The name shown to the user.
     */
    pub fn label(self) -> &'static str {
        match self {
            Self::Import => "Import",
            Self::Export => "Export",
        }
    }
}

/**
 * One planned step. `skip` holds the reason when it will not run.
 */
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedStep {
    pub name: &'static str,
    pub skip: Option<&'static str>,
    pub risky: bool,
}

impl PlannedStep {
    /**
     * A step that always runs.
     */
    fn new(name: &'static str) -> Self {
        Self { name, skip: None, risky: false }
    }

    /**
     * A step that runs only when `on` is set, with the reason shown otherwise.
     */
    fn only_if(name: &'static str, on: bool, reason: &'static str) -> Self {
        Self { name, skip: (!on).then_some(reason), risky: false }
    }

    /**
     * Mark a step that cannot be undone.
     */
    fn risky(mut self) -> Self {
        self.risky = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Pending,
    Running,
    Done,
    Warning,
    Skipped(String),
    Failed,
    Cancelled,
}

#[derive(Debug)]
pub enum Event {
    Step(usize, Status),
    Line(String),
    Finished(RunResult),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Success,
    Warning,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct RunResult {
    pub end: End,
    pub failed_step: Option<&'static str>,
    pub message: String,
    pub next: String,
    pub log: Option<PathBuf>,
    /**
     * Dump files made by a finished export.
     */
    pub dump: Vec<PathBuf>,
    /**
     * Files left by a failed export. Only files this run created are listed.
     */
    pub incomplete: Vec<PathBuf>,
    /**
     * The text of every SQL task that is done, so a retry does not run it again.
     */
    pub done: Vec<String>,
}

/**
 * Where a retry goes on after a failed run. The default is a run from the start.
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resume {
    /**
     * The first step that changes the database again. The ones before it are done.
     */
    pub from: Option<&'static str>,
    /**
     * The text of the SQL tasks that are done.
     */
    pub done: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Passwords {
    pub admin: Option<Secret>,
    pub import: Option<Secret>,
    pub export: Option<Secret>,
    pub new_user: Option<Secret>,
}

/**
 * What the user agreed to. The workflow works out both lists again and
 * refuses to start when they differ.
 */
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Confirmation {
    pub risks: Vec<String>,
    pub tasks: Vec<SqlTask>,
    /**
     * The SQL text of each task, so a file changed later is noticed.
     */
    pub scripts: Vec<String>,
}

pub struct Job {
    pub settings: Settings,
    pub passwords: Passwords,
    pub confirmation: Confirmation,
    pub resume: Resume,
    pub paths: AppPaths,
    pub low_space: u64,
}

/**
 * The steps of a run with these settings. A retry goes on at `from`.
 */
pub fn plan(kind: Kind, settings: &Settings, from: Option<&str>) -> Vec<PlannedStep> {
    match kind {
        Kind::Import => import::plan(settings, from),
        Kind::Export => export::plan(settings),
    }
}

/**
 * Check everything that can be checked without a database.
 */
pub fn precheck(kind: Kind, job: &Job) -> Result<()> {
    match kind {
        Kind::Import => import::check(job).map(|_| ()),
        Kind::Export => export::check(job).map(|_| ()),
    }
}

/**
 * Run on a background thread. Always ends with one `Event::Finished`.
 */
pub fn run(kind: Kind, job: Job, events: Sender<Event>, cancel: Arc<AtomicBool>) {
    let result = execute(kind, &job, &events, &cancel);
    let _ = events.send(Event::Finished(result));
}

/**
 * A failed result with advice on what to do.
 */
fn failed(step: Option<&'static str>, message: String) -> RunResult {
    RunResult {
        end: End::Failed,
        failed_step: step,
        next: advice(step, &message),
        message,
        log: None,
        dump: Vec::new(),
        incomplete: Vec::new(),
        done: Vec::new(),
    }
}

/**
 * Take the lock, open the log and run every step. The lock is freed at the end, even after a crash.
 */
fn execute(kind: Kind, job: &Job, events: &Sender<Event>, cancel: &AtomicBool) -> RunResult {
    let steps = plan(kind, &job.settings, job.resume.from);
    let prepared = lock(&job.paths).and_then(|lock| Ok((lock, RunLog::create(kind, &job.paths)?)));
    let (_lock, log) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            let _ = events.send(Event::Step(0, Status::Failed));
            return RunResult { done: job.resume.done.clone(), ..failed(Some(CONFIGURATION), format!("{error:#}")) };
        }
    };
    let log_path = log.path.clone();
    let mut runner = Runner {
        job,
        events,
        cancel,
        steps,
        log,
        warnings: Vec::new(),
        stopped: None,
        dump: Vec::new(),
        incomplete: Vec::new(),
        done: job.resume.done.clone(),
    };
    runner.line(&format!("{} started. Passwords are hidden in this output.", kind.label()));
    if let Some(step) = job.resume.from {
        runner.line(&format!("Retry of a failed run. It goes on at: {step}"));
    }
    let _ = match kind {
        Kind::Import => import::run(&mut runner),
        Kind::Export => export::run(&mut runner),
    };
    let result = runner.finish(kind);
    RunResult { log: Some(log_path), ..result }
}

/**
 * Allow only one run at a time on this Windows account.
 */
fn lock(paths: &AppPaths) -> Result<File> {
    fs::create_dir_all(&paths.root).with_context(|| format!("Cannot create {}", paths.root.display()))?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(paths.root.join("run.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            bail!("Another import or export is running. Only one can run at a time.")
        }
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

struct RunLog {
    path: PathBuf,
    file: File,
}

impl RunLog {
    /**
     * A new file for every run. An existing log is never overwritten.
     */
    fn create(kind: Kind, paths: &AppPaths) -> Result<Self> {
        let folder = paths.logs();
        fs::create_dir_all(&folder).with_context(|| format!("Cannot create {}", folder.display()))?;
        let base = format!("{}_{}", kind.label().to_lowercase(), Local::now().format("%Y%m%d_%H%M%S"));
        for number in 1..1000 {
            let name = if number == 1 { format!("{base}.log") } else { format!("{base}_{number}.log") };
            let path = folder.join(name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("Cannot create {}", path.display()));
                }
            }
        }
        bail!("Cannot create a new log file in {}.", folder.display())
    }
}

/**
 * Returned by a step to end the run. The reason is kept in the runner.
 */
#[derive(Debug)]
pub struct Stop;

struct Stopped {
    step: &'static str,
    message: String,
    cancelled: bool,
}

pub struct Runner<'a> {
    pub job: &'a Job,
    pub cancel: &'a AtomicBool,
    events: &'a Sender<Event>,
    steps: Vec<PlannedStep>,
    log: RunLog,
    warnings: Vec<String>,
    stopped: Option<Stopped>,
    dump: Vec<PathBuf>,
    incomplete: Vec<PathBuf>,
    done: Vec<String>,
}

impl Runner<'_> {
    /**
     * Show and log one line with every password removed.
     */
    pub fn line(&mut self, text: &str) {
        let passwords = &self.job.passwords;
        let secrets: Vec<&str> = [&passwords.admin, &passwords.import, &passwords.export, &passwords.new_user]
            .into_iter()
            .flatten()
            .map(Secret::expose)
            .collect();
        let text = clean_line(text, &secrets);
        let _ = writeln!(self.log.file, "{} {text}", Local::now().format("%Y-%m-%d %H:%M:%S"));
        let _ = self.events.send(Event::Line(text));
    }

    /**
     * Show a warning and end the run with warnings.
     */
    pub fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.line(&format!("Warning: {text}"));
        self.warnings.push(text);
    }

    /**
     * Run one step, or skip it when the plan says so.
     */
    pub fn step<T: Default>(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T, Stop> {
        let index = self.steps.iter().position(|step| step.name == name).expect("step is in the plan");
        if let Some(reason) = self.steps[index].skip {
            self.line(&format!("- {name}: skipped. {reason}"));
            self.status(index, Status::Skipped(reason.into()));
            return Ok(T::default());
        }
        let result = if self.cancelled() {
            Err(anyhow::anyhow!("Cancelled."))
        } else {
            self.line(&format!("> {name}"));
            self.status(index, Status::Running);
            let warnings = self.warnings.len();
            work(self).inspect(|_| {
                let status = if self.warnings.len() > warnings { Status::Warning } else { Status::Done };
                self.status(index, status);
            })
        };
        result.map_err(|error| {
            let cancelled = self.cancelled();
            let message = format!("{error:#}");
            self.line(&format!("{name} {}: {message}", if cancelled { "cancelled" } else { "failed" }));
            self.status(index, if cancelled { Status::Cancelled } else { Status::Failed });
            for later in index + 1..self.steps.len() {
                let reason = if cancelled { "Run was cancelled" } else { "An earlier step failed" };
                self.status(later, Status::Skipped(reason.into()));
            }
            self.stopped = Some(Stopped { step: name, message, cancelled });
            Stop
        })
    }

    /**
     * Whether the user asked to stop.
     */
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /**
     * Report the status of a step to the window.
     */
    fn status(&self, index: usize, status: Status) {
        let _ = self.events.send(Event::Step(index, status));
    }

    /**
     * Build the final result, with passwords removed from its message.
     */
    fn finish(mut self, kind: Kind) -> RunResult {
        let mut result = match self.stopped.take() {
            Some(stopped) if stopped.cancelled => RunResult {
                end: End::Cancelled,
                next: match kind {
                    Kind::Import => "Data already committed is still in the database. Check the target schema before you run the import again.",
                    Kind::Export => "The dump file is not usable. The database was not changed.",
                }
                .into(),
                ..failed(Some(stopped.step), "Cancelled by user.".into())
            },
            Some(stopped) => failed(Some(stopped.step), stopped.message),
            None if self.warnings.is_empty() => RunResult {
                end: End::Success,
                next: String::new(),
                ..failed(None, "All steps finished.".into())
            },
            None => RunResult {
                end: End::Warning,
                next: "Read the warnings, then check the objects they name.".into(),
                ..failed(None, self.warnings.join("\n"))
            },
        };
        let passwords = &self.job.passwords;
        for secret in
            [&passwords.admin, &passwords.import, &passwords.export, &passwords.new_user].into_iter().flatten()
        {
            result.message =
                result.message.lines().map(|line| clean_line(line, &[secret.expose()])).collect::<Vec<_>>().join("\n");
        }
        result.dump = std::mem::take(&mut self.dump);
        result.incomplete = std::mem::take(&mut self.incomplete);
        result.done = std::mem::take(&mut self.done);
        self.line(match result.end {
            End::Success => "Finished successfully.",
            End::Warning => "Finished with warnings.",
            End::Failed => "Stopped because a step failed.",
            End::Cancelled => "Cancelled by user.",
        });
        result
    }

    /**
     * Run a user's SQL task in `folder`, where its relative @ includes are.
     */
    fn task_sql(&self, logon: &Secret, body: &str, folder: &Path) -> Result<SqlOutcome> {
        oracle::no_login_script(folder)?;
        let sqlplus = Tool::SqlPlus.resolve(&self.job.settings.tools)?;
        oracle::run_sql(&sqlplus, folder, false, logon, body, None, self.cancel)
    }

    /**
     * Run a SQL script written by this app and fail on any error.
     */
    fn own_sql(&self, logon: &Secret, body: &str, timeout: Option<Duration>) -> Result<SqlOutcome> {
        let sqlplus = Tool::SqlPlus.resolve(&self.job.settings.tools)?;
        oracle::run_sql(&sqlplus, &self.job.paths.root, true, logon, body, timeout, self.cancel)?.into_result()
    }

    /**
     * Run imp.exe or exp.exe with its options in a parameter file.
     * The logon prompts are cut from the output, because they are printed without a line break.
     */
    fn oracle_tool(&mut self, tool: Tool, parameters: &[String], logon: Secret) -> Result<()> {
        let program = tool.resolve(&self.job.settings.tools)?;
        let work = self.log.path.with_extension("work");
        fs::create_dir(&work).with_context(|| format!("Cannot create {}", work.display()))?;
        let result = fs::write(work.join("run.par"), parameters.join("\r\n") + "\r\n")
            .context("Cannot write the parameter file")
            .and_then(|()| {
                for parameter in parameters {
                    self.line(&format!("  {parameter}"));
                }
                let cancel = self.cancel;
                process::run(
                    Command::new(&program).arg("PARFILE=run.par").current_dir(&work),
                    Some(Secret::new(format!("{}\n", logon.expose()))),
                    None,
                    cancel,
                    &mut |line| {
                        let line = line.trim_start_matches("Username: ").trim_start_matches("Password: ");
                        self.line(line);
                    },
                )
            });
        let _ = fs::remove_dir_all(&work);
        let outcome = result?;
        ensure!(!outcome.cancelled, "Cancelled.");
        match oracle::judge(&outcome) {
            Verdict::Good => {}
            Verdict::Warning(text) => self.warn(text),
            Verdict::Failed(text) => bail!("{text}"),
        }
        Ok(())
    }

    /**
     * Find each tool and log its version. Returns the version of the first one.
     */
    fn resolve_tools(&mut self, tools: &[Tool]) -> Result<String> {
        let mut main_version = String::new();
        for (index, tool) in tools.iter().enumerate() {
            let path = tool.resolve(&self.job.settings.tools)?;
            let version = tool.version(&path);
            self.line(&format!(
                "{}: {} ({})",
                tool.file_name(),
                version.as_deref().unwrap_or("version not known"),
                path.display()
            ));
            if index == 0 {
                main_version = version.unwrap_or_default();
            }
        }
        Ok(main_version)
    }

    /**
     * Warn when a tool and the database are of different releases.
     */
    fn check_release(&mut self, tool: Tool, version: &str, database: &str) {
        let (Some(a), Some(b)) = (oracle::release(version), oracle::release(database)) else { return };
        if a != b {
            self.warn(format!(
                "{} is version {version} but the database is {database}. Check the Oracle documentation for which versions work together.",
                tool.file_name()
            ));
        }
    }
}

/**
 * Facts about a session, printed by a read-only script.
 */
#[derive(Debug, Default, Clone)]
pub struct Probe {
    /**
     * Identifies the database, so two sessions can be compared.
     */
    pub database: String,
    pub version: String,
    /**
     * The session holds one of the roles asked for.
     */
    pub full_role: bool,
    pub users: Vec<String>,
    /**
     * Those of `users` that Oracle itself made. Known from version 12.1 on.
     */
    pub system: Vec<String>,
}

/**
 * Read-only check of a logon. `users` are the accounts to look for.
 */
pub fn probe_sql(roles: &[&str], users: &[&str]) -> String {
    let roles = roles.iter().map(|role| format!("'{role}'")).collect::<Vec<_>>().join(",");
    let mut sql = format!(
        "DECLARE\n  c VARCHAR2(200);\n  n NUMBER;\nBEGIN\n\
         \x20 BEGIN\n    EXECUTE IMMEDIATE 'SELECT SYS_CONTEXT(''USERENV'',''CON_NAME'') FROM dual' INTO c;\n\
         \x20 EXCEPTION WHEN OTHERS THEN c := NULL;\n  END;\n\
         \x20 DBMS_OUTPUT.PUT_LINE('ORAFLOW_DB=' || UPPER(SYS_CONTEXT('USERENV','DB_UNIQUE_NAME') || '/' || SYS_CONTEXT('USERENV','SERVER_HOST') || '/' || c));\n\
         \x20 SELECT MAX(version) INTO c FROM product_component_version WHERE product LIKE 'Oracle%';\n\
         \x20 DBMS_OUTPUT.PUT_LINE('ORAFLOW_VERSION=' || c);\n\
         \x20 SELECT COUNT(*) INTO n FROM session_roles WHERE role IN ({roles});\n\
         \x20 DBMS_OUTPUT.PUT_LINE('ORAFLOW_ROLES=' || n);\n"
    );
    for user in users {
        sql.push_str(&format!(
            "  FOR r IN (SELECT username FROM all_users WHERE username = '{user}') LOOP\n    DBMS_OUTPUT.PUT_LINE('ORAFLOW_USER=' || r.username);\n  END LOOP;\n\
             \x20 BEGIN\n    EXECUTE IMMEDIATE 'SELECT COUNT(*) FROM all_users WHERE username = ''{user}'' AND oracle_maintained = ''Y''' INTO n;\n\
             \x20   IF n > 0 THEN DBMS_OUTPUT.PUT_LINE('ORAFLOW_SYSTEM={user}'); END IF;\n\
             \x20 EXCEPTION WHEN OTHERS THEN IF SQLCODE <> -904 THEN RAISE; END IF;\n  END;\n"
        ));
    }
    sql.push_str("END;\n/\n");
    sql
}

impl Probe {
    /**
     * Read the values that `probe_sql` printed.
     */
    pub fn read(outcome: &SqlOutcome) -> Result<Self> {
        let probe = Self {
            database: outcome.value("DB"),
            version: outcome.value("VERSION"),
            full_role: outcome.values("ROLES").any(|n| n != "0"),
            users: outcome.values("USER").map(String::from).collect(),
            system: outcome.values("SYSTEM").map(String::from).collect(),
        };
        ensure!(
            !probe.database.is_empty(),
            "The database did not answer the connection check. SQL*Plus said: {}",
            outcome.tail()
        );
        Ok(probe)
    }
}

/**
 * Connection test used by the Connections tab.
 */
pub fn test_connection(sqlplus: &Path, logon: &Secret) -> Result<String> {
    let folder = std::env::temp_dir();
    let outcome = oracle::run_sql(
        sqlplus,
        &folder,
        true,
        logon,
        &probe_sql(&["DBA"], &[]),
        Some(PROBE_TIMEOUT),
        &AtomicBool::new(false),
    )?;
    Ok(Probe::read(&outcome.into_result()?)?.version)
}

/**
 * Suggest what to do about a failure, from the Oracle code in the message.
 */
fn advice(step: Option<&str>, message: &str) -> String {
    let known: &[(&str, &str)] = &[
        (
            "SP2-1503",
            "SQL*Plus could not start. Old Oracle versions need administrator rights: open OraFlow again and choose Yes when Windows asks.",
        ),
        ("ORA-01017", "Check the username and password on the Connections tab, then test the connection."),
        ("ORA-28000", "The account is locked. Ask your DBA to unlock it."),
        ("ORA-28001", "The password has expired. Change it, then save the new one on the Connections tab."),
        ("ORA-12154", "Check the host and database name on the Connections tab."),
        ("ORA-12514", "The listener does not know this Service Name. Check it, or connect using the SID."),
        ("ORA-12505", "The listener does not know this SID. Check it, or connect using the Service Name."),
        ("ORA-12541", "Nothing listens on this host and port. Check both, and that the listener is running."),
        ("ORA-12170", "The server did not answer. Check the host, the network and the firewall."),
        ("ORA-12560", "Windows authentication works only on the database server. Use the SYS password instead."),
        ("ORA-01031", "This user lacks a privilege. Ask your DBA to grant it."),
        (
            "ORA-01940",
            "The user is still connected. Close the programs that use it, turn on Disconnect target user sessions, then press Retry.",
        ),
        (
            "ORA-01555",
            "The export took too long for the undo data. Try again at a quieter time, or ask your DBA for more undo space.",
        ),
        ("ORA-01536", "The tablespace quota is used up. Give the target user more quota."),
        ("ORA-01653", "The tablespace is full. Ask your DBA to add space."),
        ("ORA-01658", "The tablespace is full. Ask your DBA to add space."),
        ("IMP-00038", "The dump file cannot be read. It may be a Data Pump file, which this app does not support."),
        ("IMP-00010", "The file is not a classic export file, or it is made by a newer exp.exe."),
        ("IMP-00009", "The dump file is damaged or not complete. Make a new export."),
        ("EXP-00002", "The dump file could not be written. Check the free space on the drive."),
    ];
    let other = if step == Some(import::POST) {
        "The import itself is done. Correct the SQL on the Post script tab, then press Retry here."
    } else {
        "Read the message, correct the cause, then press Retry. The log has the full output."
    };
    known.iter().find(|(code, _)| message.contains(code)).map_or(other, |(_, text)| text).to_string()
}
