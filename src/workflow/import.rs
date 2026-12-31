use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};

use super::{
    COMPLETE, CONFIGURATION, Confirmation, Job, PROBE_TIMEOUT, PlannedStep, Probe, Resume, RunResult, Runner, Stop,
    TOOLS, probe_sql,
};
use crate::model::{ImportForm, Mode, Settings, SqlSource, SqlTask, Strategy};
use crate::oracle::{self, Tool};
use crate::secret::Secret;
use crate::validate;

const DUMP: &str = "Validate dump file";
const ADMIN: &str = "Test admin connection";
const CONNECTION: &str = "Test import connection";
const PRIVILEGES: &str = "Check privileges";
const KILL: &str = "Kill sessions";
const DROP: &str = "Drop user";
const CREATE: &str = "Create user";
const GRANT: &str = "Grant roles";
const IMPORT: &str = "Import dump";
pub(super) const POST: &str = "Post-import SQL";
const VERIFY: &str = "Verify target schema";

/**
 * The steps that change the database, and the last look at it, in run order.
 */
const CHANGES: &[&str] = &[KILL, DROP, CREATE, GRANT, IMPORT, POST, VERIFY];

const FULL_ROLES: &[&str] = &["DBA", "IMP_FULL_DATABASE"];
const EXTRA: &[&str] = &[
    "CONSTRAINTS",
    "FILESIZE",
    "GRANTS",
    "INDEXES",
    "RECORDLENGTH",
    "RESUMABLE",
    "RESUMABLE_NAME",
    "RESUMABLE_TIMEOUT",
    "ROWS",
    "SKIP_UNUSABLE_INDEXES",
    "STATISTICS",
];

/**
 * User setup that applies. A full import has no single target user.
 */
#[derive(Clone, Copy, Default)]
struct Setup {
    kill: bool,
    drop: bool,
    create: bool,
    grant: bool,
    dba: bool,
}

impl Setup {
    /**
     * The user setup that these options ask for.
     */
    fn of(form: &ImportForm) -> Self {
        if form.mode == Mode::Full {
            return Self::default();
        }
        Self {
            kill: form.kill_sessions,
            drop: form.strategy.drops(),
            create: form.strategy.creates(),
            grant: form.grant_roles,
            dba: form.grant_dba,
        }
    }

    /**
     * Whether any setup is needed.
     */
    fn any(self) -> bool {
        self.kill || self.drop || self.create || self.grant || self.dba
    }
}

/**
 * The place of a step among those that change the database. The checks before them have none.
 */
fn rank(step: &str) -> Option<usize> {
    CHANGES.iter().position(|name| *name == step)
}

/**
 * Whether a run that goes on at `from` still has this step to do.
 */
fn still_runs(step: &str, from: Option<&str>) -> bool {
    from.is_none_or(|from| rank(step) >= rank(from))
}

/**
 * What a retry runs after `result`: the settings, and the step where it goes on.
 * The checks always run again. Changes that are done are not repeated, so the retry must have the same target.
 * An import that recreates its user starts over, because a half filled schema cannot be completed.
 */
pub fn resume(old: &Settings, was: &Resume, result: &RunResult, now: &Settings) -> Result<(Settings, Resume)> {
    let failed = result.failed_step.filter(|step| rank(step) > rank(DROP));
    let from = failed.into_iter().chain(was.from).max_by_key(|step| rank(step));
    let Some(from) = from.filter(|step| *step != IMPORT || !Setup::of(&old.import).drop) else {
        return Ok((now.clone(), Resume::default()));
    };
    let same = |settings: &Settings| {
        let form = &settings.import;
        let text = [&form.dump, &form.from_user, &form.tables].map(|text| text.trim().to_ascii_uppercase());
        let connections = (settings.admin_uses_password, settings.admin.clone(), settings.import_connection.clone());
        (text, target(form), form.mode, form.strategy, form.show, connections)
    };
    ensure!(
        same(old) == same(now),
        "The dump file, target or connection changed after this run, so it cannot go on. Start a new import."
    );
    let mut settings = now.clone();
    let mut done = result.done.clone();
    settings.tasks.retain(|task| {
        let finished = task_body(task).ok().and_then(|(sql, _)| done.iter().position(|text| *text == sql));
        !task.enabled || finished.map(|index| done.remove(index)).is_none()
    });
    Ok((settings, Resume { from: Some(from), done: result.done.clone() }))
}

/**
 * What the user must accept before this import may start, or go on at `from`.
 * A file that cannot be read gives an empty text here; `check` reports it.
 */
pub fn required_confirmation(settings: &Settings, from: Option<&str>) -> Confirmation {
    let tasks = if still_runs(POST, from) { settings.enabled_tasks() } else { Vec::new() };
    let scripts = tasks.iter().map(|task| task_body(task).map(|(sql, _)| sql).unwrap_or_default()).collect();
    Confirmation { risks: risks(settings, from), tasks, scripts }
}

/**
 * The schema that receives the data, as typed.
 */
pub fn target(form: &ImportForm) -> String {
    let name = if form.strategy == Strategy::SameExisting { &form.from_user } else { &form.to_user };
    name.trim().to_ascii_uppercase()
}

/**
 * Every change that cannot be undone. The user must accept this exact list.
 */
fn risks(settings: &Settings, from: Option<&str>) -> Vec<String> {
    let form = &settings.import;
    let (setup, target) = (Setup::of(form), target(form));
    let mut risks = Vec::new();
    let imports = still_runs(IMPORT, from);
    if from == Some(IMPORT) {
        risks.push(
            "Retry: what the failed import already made is still there. imp.exe skips tables that exist, so check the result"
                .to_string(),
        );
    }
    if imports && form.mode == Mode::Full {
        risks.push("Full import: writes to every schema in the dump file".to_string());
    }
    if setup.kill && still_runs(KILL, from) {
        risks.push(format!("End all sessions of {target}"));
    }
    if setup.drop && still_runs(DROP, from) {
        risks.push(format!("DROP USER {target} CASCADE: permanently deletes this user and every object it owns"));
    }
    if setup.dba && still_runs(GRANT, from) {
        risks.push(format!("Grant the DBA role to {target}"));
    }
    if imports && form.ignore {
        risks.push("IGNORE=Y: adds rows to tables that already exist, which can duplicate data".into());
    }
    if imports && form.destroy {
        risks.push("DESTROY=Y: may overwrite existing tablespace data files".into());
    }
    risks
}

/**
 * The steps of an import, with the reason for each one that will be skipped. A retry goes on at `from`.
 */
pub fn plan(settings: &Settings, from: Option<&str>) -> Vec<PlannedStep> {
    let form = &settings.import;
    let setup = Setup::of(form);
    let tasks = settings.tasks.iter().any(|task| task.enabled);
    let off = if form.mode == Mode::Full { "Not used for a full import" } else { "Turned off" };
    let grant = PlannedStep::only_if(GRANT, setup.grant || setup.dba, off);
    let mut steps = vec![
        PlannedStep::new(CONFIGURATION),
        PlannedStep::new(DUMP),
        PlannedStep::new(TOOLS),
        PlannedStep::only_if(ADMIN, setup.any() || tasks, "Admin access is not needed"),
        PlannedStep::only_if(
            CONNECTION,
            !imports_as_new_user(form, settings, from),
            "The import user does not exist yet. It is tested after it is created",
        ),
        PlannedStep::new(PRIVILEGES),
        PlannedStep::only_if(KILL, setup.kill, off).risky(),
        PlannedStep::only_if(DROP, setup.drop, off).risky(),
        PlannedStep::only_if(CREATE, setup.create, off),
        if setup.dba { grant.risky() } else { grant },
        PlannedStep::new(IMPORT),
        PlannedStep::only_if(POST, tasks, "No enabled tasks"),
        PlannedStep::only_if(
            VERIFY,
            form.mode != Mode::Full && !form.show,
            if form.show { "Nothing is imported with SHOW" } else { "Not used for a full import" },
        ),
        PlannedStep::new(COMPLETE),
    ];
    for step in &mut steps {
        if step.skip.is_none() && rank(step.name).is_some() && !still_runs(step.name, from) {
            step.skip = Some("Done before the retry");
        }
    }
    steps
}

/**
 * The import user itself is the account this run will create. A retry may find it dropped, or without its roles.
 */
fn imports_as_new_user(form: &ImportForm, settings: &Settings, from: Option<&str>) -> bool {
    let new = match from {
        None => form.strategy == Strategy::CreateNew,
        Some(CREATE | GRANT) => form.strategy.creates(),
        Some(_) => false,
    };
    form.mode != Mode::Full && new && settings.import_connection.user.trim().eq_ignore_ascii_case(&target(form))
}

/**
 * Checked options. Nothing unchecked reaches SQL or the parameter file.
 */
#[derive(Default)]
pub(super) struct Checked {
    from: String,
    to: String,
    roles: Vec<String>,
    default_tablespace: Option<String>,
    temp_tablespace: Option<String>,
    quota: Option<String>,
    parameters: Vec<String>,
}

/**
 * Check a name that may be left empty.
 */
fn optional_name(raw: &str, label: &str) -> Result<Option<String>> {
    if raw.trim().is_empty() { Ok(None) } else { validate::identifier(raw, label).map(Some) }
}

/**
 * Quote a name that holds a #, which would start a comment in a parameter file.
 */
fn quote_hash(name: &str) -> String {
    if name.contains('#') { format!("\"{name}\"") } else { name.to_string() }
}

/**
 * Check every option and build the imp.exe parameters.
 */
pub(super) fn check(job: &Job) -> Result<Checked> {
    let settings = &job.settings;
    let form = &settings.import;
    let setup = Setup::of(form);
    let mut checked = Checked::default();
    let mut parameters = Vec::new();
    let yes_no = |on: bool| if on { "Y" } else { "N" };

    if form.mode == Mode::Full {
        parameters.push("FULL=Y".to_string());
    } else {
        checked.from = validate::identifier(&form.from_user, "Schema in the dump file")?;
        checked.to = validate::identifier(&target(form), "Import into schema")?;
        if setup.any() {
            ensure!(
                !validate::is_system_user(&checked.to),
                "{} is an Oracle system account. This app does not change system accounts.",
                checked.to
            );
        }
        parameters.push(format!("FROMUSER={}", quote_hash(&checked.from)));
        parameters.push(format!("TOUSER={}", quote_hash(&checked.to)));
    }
    if form.mode == Mode::Tables {
        let tables = validate::identifier_list(&form.tables, "Tables to import")?;
        let tables: Vec<_> = tables.iter().map(|table| quote_hash(table)).collect();
        parameters.push(format!("TABLES=({})", tables.join(",")));
    }
    if setup.create {
        let password = job.passwords.new_user.as_ref().map(Secret::expose).unwrap_or_default();
        validate::password(password, "New user password")?;
        checked.default_tablespace = optional_name(&form.default_tablespace, "Default tablespace")?;
        checked.temp_tablespace = optional_name(&form.temp_tablespace, "Temporary tablespace")?;
        if !form.quota.trim().is_empty() {
            checked.quota = Some(validate::quota(&form.quota)?);
            ensure!(checked.default_tablespace.is_some(), "A tablespace quota needs a default tablespace.");
        }
        if settings.import_connection.user.trim().eq_ignore_ascii_case(&checked.to) {
            ensure!(
                job.passwords.import.as_ref().is_some_and(|p| p.expose() == password),
                "{} is also the import user, so the new user password must be the same as the import user password.",
                checked.to
            );
        }
    }
    if setup.grant {
        checked.roles = validate::identifier_list(&form.roles, "Roles to grant")?;
        ensure!(!checked.roles.iter().any(|role| role == "DBA"), "Use the Grant DBA role option for the DBA role.");
    }
    if setup.dba {
        checked.roles.push("DBA".into());
    }
    if form.show {
        ensure!(
            !setup.any() && settings.enabled_tasks().is_empty(),
            "SHOW imports nothing, so it cannot be used with user changes or SQL tasks."
        );
    }

    parameters.push(format!("IGNORE={}", yes_no(form.ignore)));
    parameters.push(format!("DESTROY={}", yes_no(form.destroy)));
    parameters.push(format!("COMMIT={}", yes_no(form.commit)));
    parameters.push(format!("SHOW={}", yes_no(form.show)));
    parameters.push(format!("COMPILE={}", yes_no(form.compile)));
    if let Some(value) = validate::number(&form.buffer, "Buffer size", 100_000_000)? {
        parameters.push(format!("BUFFER={value}"));
    }
    if let Some(value) = validate::number(&form.feedback, "Progress rows", 1_000_000_000)? {
        parameters.push(format!("FEEDBACK={value}"));
    }
    if !form.log.trim().is_empty() {
        parameters.push(log_parameter(&form.log)?);
    }
    parameters.extend(validate::extra_parameters(&form.extra, EXTRA)?);
    checked.parameters = parameters;

    oracle::user_logon(&settings.import_connection, job.passwords.import.as_ref(), "Import")?;
    if setup.any() || !settings.enabled_tasks().is_empty() {
        oracle::admin_logon(settings.admin_uses_password, &settings.admin, job.passwords.admin.as_ref())?;
    }
    for task in settings.enabled_tasks() {
        task_body(&task).with_context(|| format!("SQL task {}", task.name))?;
    }
    Ok(checked)
}

/**
 * `LOG=` for a log path chosen by the user. It must be a new file.
 */
pub(super) fn log_parameter(raw: &str) -> Result<String> {
    let path = Path::new(raw.trim());
    let text = validate::oracle_path(path, "Log file")?;
    ensure!(!path.exists(), "The log file already exists: {text}");
    ensure!(path.parent().is_some_and(Path::is_dir), "The log folder does not exist: {text}");
    Ok(format!("LOG=\"{text}\""))
}

/**
 * The SQL text of a task and the folder it runs in.
 * A file runs in its own folder, which keeps relative @ includes working.
 */
fn task_body(task: &SqlTask) -> Result<(String, Option<PathBuf>)> {
    let (text, folder) = match &task.source {
        SqlSource::Inline(text) => (text.clone(), None),
        SqlSource::File(path) => {
            validate::sql_file(path)?;
            let text = std::fs::read_to_string(path)
                .map_err(|_| anyhow!("{} cannot be read as UTF-8 text.", path.display()))?;
            let folder = path.parent().map(Path::to_path_buf);
            folder.as_deref().map_or(Ok(()), oracle::no_login_script)?;
            (text.trim_start_matches('\u{feff}').to_string(), folder)
        }
    };
    ensure!(!text.trim().is_empty(), "There is no SQL to run.");
    Ok((text, folder))
}

pub struct DumpInfo {
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    /**
     * Version of the exp.exe that made it. `None` when the start is not known.
     */
    pub version: Option<String>,
}

/**
 * Look at a dump file without changing it.
 */
pub fn inspect(path: &Path) -> Result<DumpInfo> {
    let size = validate::dump_file(path)?;
    let modified = path.metadata().and_then(|info| info.modified()).ok();
    Ok(DumpInfo { size, modified, version: dump_version(path)? })
}

/**
 * The exp.exe version written at the start of a classic dump.
 */
fn dump_version(path: &Path) -> Result<Option<String>> {
    let mut head = Vec::new();
    File::open(path)?.take(8192).read_to_end(&mut head)?;
    let head = String::from_utf8_lossy(&head);
    if let Some(at) = head.find("EXPORT:V") {
        let version = head[at + 8..].chars().take_while(|c| c.is_ascii_digit() || *c == '.');
        return Ok(Some(version.collect()));
    }
    ensure!(
        !head.contains("SYS_EXPORT_"),
        "This is a Data Pump file made with expdp. Only classic exp.exe dumps are supported."
    );
    Ok(None)
}

/**
 * Run the import. Nothing is changed before all checks pass, and only the confirmed SQL text is run.
 */
pub fn run(r: &mut Runner) -> Result<(), Stop> {
    let job = r.job;
    let settings = &job.settings;
    let form = &settings.import;
    let setup = Setup::of(form);
    let dump = PathBuf::from(form.dump.trim());
    let from = job.resume.from;
    let new_user = imports_as_new_user(form, settings, from);

    let mut checked = r.step(CONFIGURATION, |_| {
        let required = required_confirmation(settings, from);
        ensure!(
            job.confirmation.scripts == required.scripts || job.confirmation.tasks != required.tasks,
            "A .sql file changed after you confirmed this run. Nothing was changed. Check the file and start again."
        );
        ensure!(
            job.confirmation == required,
            "The risky changes and SQL tasks of this run were not confirmed. Nothing was changed."
        );
        check(job)
    })?;
    let tasks = r.step(DUMP, |r| {
        let text = validate::oracle_path(&dump, "Dump file")?;
        let info = inspect(&dump)?;
        r.line(&format!("{text}, {} bytes", info.size));
        match info.version {
            Some(version) => r.line(&format!("Made by exp.exe version {version}")),
            None => r.warn("The file does not start like a classic exp.exe dump. imp.exe may refuse it."),
        }
        let mut files = vec![dump.clone()];
        let parts = validate::existing_parts(&dump);
        if checked.parameters.iter().any(|p| p.starts_with("FILESIZE=")) {
            files = parts;
        } else if parts.len() > 1 {
            r.warn(format!(
                "{} looks like part 2 of this dump. For a split dump, add the FILESIZE used for the export to the extra imp.exe parameters.",
                parts[1].display()
            ));
        }
        let files = files
            .iter()
            .map(|file| validate::oracle_path(file, "Dump file").map(|text| format!("\"{text}\"")))
            .collect::<Result<Vec<_>>>()?;
        checked.parameters.insert(0, format!("FILE=({})", files.join(",")));
        settings
            .enabled_tasks()
            .into_iter()
            .zip(&job.confirmation.scripts)
            .map(|(task, sql)| task_body(&task).map(|(_, folder)| (task, sql.clone(), folder)))
            .collect::<Result<Vec<_>>>()
    })?;
    let imp_version = r.step(TOOLS, |r| {
        let version = r.resolve_tools(&[Tool::Imp, Tool::SqlPlus])?;
        if let (Some(tool), Some(made)) =
            (oracle::release(&version), dump_version(&dump)?.as_deref().and_then(oracle::release))
            && tool < made
        {
            r.warn(
                "imp.exe is older than the exp.exe that made this dump. Use an imp.exe of the same version or newer.",
            );
        }
        Ok(version)
    })?;

    let names: Vec<&str> = [checked.to.as_str()].into_iter().filter(|name| !name.is_empty()).collect();
    let probe = probe_sql(FULL_ROLES, &names);
    let admin = r.step(ADMIN, |r| {
        let logon = admin_logon(r)?;
        Probe::read(&r.own_sql(&logon, &probe, Some(PROBE_TIMEOUT))?)
    })?;
    let import = r.step(CONNECTION, |r| {
        let logon = import_logon(r)?;
        let import = Probe::read(&r.own_sql(&logon, &probe, Some(PROBE_TIMEOUT))?)?;
        r.check_release(Tool::Imp, &imp_version, &import.version);
        Ok(import)
    })?;

    r.step(PRIVILEGES, |r| {
        if !admin.database.is_empty() && !new_user {
            same_database(&admin, &import)?;
        }
        if form.mode == Mode::Full {
            ensure!(import.full_role, "A full import needs an import user with the IMP_FULL_DATABASE or DBA role.");
            return Ok(());
        }
        ensure!(
            !setup.any() || !admin.system.contains(&checked.to),
            "{} is an Oracle system account. This app does not change system accounts.",
            checked.to
        );
        let exists = admin.users.contains(&checked.to) || import.users.contains(&checked.to);
        let expected = match from {
            None => form.strategy != Strategy::CreateNew,
            Some(step) => step != CREATE,
        };
        if expected {
            ensure!(exists, "{} does not exist in the target database.", checked.to);
        } else {
            ensure!(!exists, "{} already exists. Pick another name, or choose another target option.", checked.to);
        }
        let own = settings.import_connection.user.trim().eq_ignore_ascii_case(&checked.to);
        ensure!(
            own || import.full_role,
            "Importing into another schema needs an import user with the IMP_FULL_DATABASE or DBA role."
        );
        if setup.any() {
            check_names(r, &checked)?;
        }
        Ok(())
    })?;

    r.step(KILL, |r| admin_sql(r, &kill_sql(&checked.to)))?;
    r.step(DROP, |r| admin_sql(r, &format!("DROP USER \"{}\" CASCADE;", checked.to)))?;
    r.step(CREATE, |r| {
        let password = job.passwords.new_user.as_ref().context("New user password is required.")?;
        admin_sql(r, &create_sql(&checked, password))?;
        if new_user && !setup.grant && !setup.dba {
            bail!("{} cannot log on without a role. Turn on Grant roles to target user.", checked.to);
        }
        Ok(())
    })?;
    r.step(GRANT, |r| {
        let grants: Vec<_> =
            checked.roles.iter().map(|role| format!("GRANT \"{role}\" TO \"{}\";", checked.to)).collect();
        admin_sql(r, &grants.join("\n"))
    })?;
    r.step(IMPORT, |r| {
        let logon = import_logon(r)?;
        if new_user {
            let created = Probe::read(&r.own_sql(&logon, &probe, Some(PROBE_TIMEOUT))?)?;
            same_database(&admin, &created)?;
        }
        r.oracle_tool(Tool::Imp, &checked.parameters, logon)
    })?;
    r.step(POST, |r| run_tasks(r, &tasks, &checked.to))?;
    r.step(VERIFY, |r| {
        let logon = import_logon(r)?;
        let sql = format!(
            "SELECT 'ORAFLOW_OBJECTS=' || COUNT(*) FROM all_objects WHERE owner = '{0}';\n\
             SELECT 'ORAFLOW_INVALID=' || COUNT(*) FROM all_objects WHERE owner = '{0}' AND status = 'INVALID';",
            checked.to
        );
        let found = r.own_sql(&logon, &sql, None)?;
        let (objects, invalid) = (found.value("OBJECTS"), found.value("INVALID"));
        r.line(&format!("{} has {objects} objects, {invalid} of them invalid.", checked.to));
        if objects == "0" {
            r.warn(format!("{} has no objects after the import.", checked.to));
        } else if invalid != "0" {
            r.warn(format!("{} has {invalid} invalid objects. Recompile and check them.", checked.to));
        }
        Ok(())
    })?;
    r.step(COMPLETE, |_| Ok(()))
}

/**
 * The SYSDBA logon.
 */
fn admin_logon(r: &Runner) -> Result<Secret> {
    let settings = &r.job.settings;
    oracle::admin_logon(settings.admin_uses_password, &settings.admin, r.job.passwords.admin.as_ref())
}

/**
 * The logon of the import user.
 */
fn import_logon(r: &Runner) -> Result<Secret> {
    oracle::user_logon(&r.job.settings.import_connection, r.job.passwords.import.as_ref(), "Import")
}

/**
 * Run this app's own SQL as SYSDBA.
 */
fn admin_sql(r: &mut Runner, sql: &str) -> Result<()> {
    let logon = admin_logon(r)?;
    r.own_sql(&logon, sql, None).map(|_| ())
}

/**
 * Refuse to go on when admin and import user are in different databases.
 */
fn same_database(admin: &Probe, import: &Probe) -> Result<()> {
    ensure!(
        admin.database == import.database,
        "The admin and import connections reach different databases ({} and {}). Nothing was dropped or imported. For a pluggable database, use the SYS password with its Service Name.",
        admin.database,
        import.database
    );
    Ok(())
}

/**
 * Make sure tablespaces and roles exist before anything is dropped.
 */
fn check_names(r: &mut Runner, checked: &Checked) -> Result<()> {
    let mut wanted = Vec::new();
    let mut sql = String::new();
    for name in [&checked.default_tablespace, &checked.temp_tablespace].into_iter().flatten() {
        wanted.push(("Tablespace", name));
        sql.push_str(&format!(
            "SELECT 'ORAFLOW_NAME=Tablespace ' || tablespace_name FROM dba_tablespaces WHERE tablespace_name = '{name}';\n"
        ));
    }
    for name in &checked.roles {
        wanted.push(("Role", name));
        sql.push_str(&format!("SELECT 'ORAFLOW_NAME=Role ' || role FROM dba_roles WHERE role = '{name}';\n"));
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let logon = admin_logon(r)?;
    let outcome = r.own_sql(&logon, &sql, Some(PROBE_TIMEOUT))?;
    let found: HashSet<&str> = outcome.values("NAME").collect();
    for (kind, name) in wanted {
        ensure!(
            found.contains(format!("{kind} {name}").as_str()),
            "{kind} {name} does not exist in the target database. Nothing was changed."
        );
    }
    Ok(())
}

/**
 * End the user's sessions, then wait up to 15 seconds for them to go.
 */
fn kill_sql(user: &str) -> String {
    format!(
        "DECLARE\n  n NUMBER;\nBEGIN\n\
         \x20 FOR s IN (SELECT sid, serial# AS serial FROM v$session WHERE username = '{user}') LOOP\n\
         \x20   BEGIN\n      EXECUTE IMMEDIATE 'ALTER SYSTEM KILL SESSION ''' || s.sid || ',' || s.serial || ''' IMMEDIATE';\n\
         \x20   EXCEPTION WHEN OTHERS THEN IF SQLCODE NOT IN (-30, -31) THEN RAISE; END IF;\n    END;\n  END LOOP;\n\
         \x20 FOR i IN 1 .. 15 LOOP\n    SELECT COUNT(*) INTO n FROM v$session WHERE username = '{user}';\n\
         \x20   EXIT WHEN n = 0;\n    DBMS_LOCK.SLEEP(1);\n  END LOOP;\nEND;\n/"
    )
}

/**
 * The CREATE USER statement. It holds the password and goes only through stdin.
 */
fn create_sql(checked: &Checked, password: &Secret) -> String {
    let mut sql = format!("CREATE USER \"{}\" IDENTIFIED BY \"{}\"", checked.to, password.expose());
    if let Some(name) = &checked.default_tablespace {
        sql.push_str(&format!("\nDEFAULT TABLESPACE \"{name}\""));
        if let Some(quota) = &checked.quota {
            sql.push_str(&format!("\nQUOTA {quota} ON \"{name}\""));
        }
    }
    if let Some(name) = &checked.temp_tablespace {
        sql.push_str(&format!("\nTEMPORARY TABLESPACE \"{name}\""));
    }
    sql + ";"
}

/**
 * Run the user's SQL tasks in order. Each task decides whether its failure stops the rest.
 * Names without a schema mean `schema`, the target of the import. A full import has none, so they mean SYS.
 */
fn run_tasks(r: &mut Runner, tasks: &[(SqlTask, String, Option<PathBuf>)], schema: &str) -> Result<()> {
    let logon = admin_logon(r)?;
    let enter = if schema.is_empty() {
        String::new()
    } else {
        format!("SET FEEDBACK OFF\nALTER SESSION SET CURRENT_SCHEMA = \"{schema}\";\nSET FEEDBACK 6\n")
    };
    for (task, sql, folder) in tasks {
        r.line(&format!("SQL task: {}", task.name));
        let folder = folder.clone().unwrap_or_else(|| r.job.paths.root.clone());
        let outcome = r.task_sql(&logon, &format!("{enter}{sql}"), &folder)?;
        for line in outcome.lines.iter().filter(|line| oracle::safe_task_line(line)) {
            r.line(line);
        }
        ensure!(!outcome.cancelled, "Cancelled.");
        match outcome.error {
            Some(error) if task.stop_on_failure => bail!("SQL task {} failed: {error}", task.name),
            Some(error) => r.warn(format!("SQL task {} failed: {error}", task.name)),
            None if outcome.lines.iter().any(|line| line.contains("compilation errors")) => {
                r.warn(format!("SQL task {} made an object with compilation errors.", task.name));
                r.done.push(sql.clone());
            }
            None => r.done.push(sql.clone()),
        }
    }
    Ok(())
}
