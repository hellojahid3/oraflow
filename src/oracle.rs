use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Result, anyhow, bail, ensure};

use crate::model::{Connection, Tools};
use crate::process::{self, Outcome};
use crate::secret::Secret;
use crate::validate;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Imp,
    Exp,
    SqlPlus,
}

impl Tool {
    pub const ALL: [Tool; 3] = [Tool::Imp, Tool::Exp, Tool::SqlPlus];

    /**
     * The file name this tool must have.
     */
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Imp => "imp.exe",
            Self::Exp => "exp.exe",
            Self::SqlPlus => "sqlplus.exe",
        }
    }

    /**
     * The path to use: the one picked by the user, or the first on PATH.
     */
    pub fn resolve(self, tools: &Tools) -> Result<PathBuf> {
        let picked = match self {
            Self::Imp => &tools.imp,
            Self::Exp => &tools.exp,
            Self::SqlPlus => &tools.sqlplus,
        };
        if let Some(path) = picked {
            self.check(path)?;
            return Ok(path.clone());
        }
        let path_list = std::env::var_os("PATH").unwrap_or_default();
        self.find_in(&path_list)
            .ok_or_else(|| anyhow!("{} was not found on PATH. Pick it on the Connections tab.", self.file_name()))
    }

    /**
     * The first usable copy in a PATH-style list. Relative folders are ignored.
     */
    fn find_in(self, path_list: &OsStr) -> Option<PathBuf> {
        std::env::split_paths(path_list)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(self.file_name()))
            .find(|path| self.check(path).is_ok())
    }

    /**
     * Make sure the file exists, has the right name and is a Windows program.
     */
    pub fn check(self, path: &Path) -> Result<()> {
        ensure!(path.is_file(), "{} was not found at {}.", self.file_name(), path.display());
        ensure!(
            path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(self.file_name())),
            "Pick the file named {}.",
            self.file_name()
        );
        let mut magic = [0u8; 2];
        File::open(path)?.read_exact(&mut magic).ok();
        ensure!(&magic == b"MZ", "{} is not a Windows program.", path.display());
        Ok(())
    }

    /**
     * Ask the tool for its version. This does not connect to a database.
     */
    pub fn version(self, path: &Path) -> Option<String> {
        let arg = if self == Self::SqlPlus { "-V" } else { "help=y" };
        let outcome = process::run(
            Command::new(path).arg(arg),
            None,
            Some(Duration::from_secs(10)),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .ok()?;
        outcome.lines.iter().find_map(|line| {
            let rest = &line[line.find("Release ")? + "Release ".len()..];
            let version = rest.split_whitespace().next()?;
            version.starts_with(|c: char| c.is_ascii_digit()).then(|| version.to_string())
        })
    }
}

/**
 * `11.2.0.4.0` or `11.02.00` becomes `(11, 2)`.
 */
pub fn release(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??))
}

/**
 * The part of a logon after `@`. A SID needs the full descriptor, because EZConnect has no form for it.
 */
fn connect_target(connection: &Connection) -> Result<String> {
    let host = validate::host(&connection.host)?;
    let port = validate::port(&connection.port)?;
    let database = validate::database_name(&connection.database)?;
    Ok(if connection.by_sid {
        let host = host.trim_matches(['[', ']']);
        format!("(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST={host})(PORT={port}))(CONNECT_DATA=(SID={database})))")
    } else {
        format!("//{host}:{port}/{database}")
    })
}

/**
 * Put quotes around a password unless it is a plain word.
 */
fn quoted_password(password: &str) -> String {
    let plain = password.starts_with(|c: char| c.is_ascii_alphabetic())
        && password.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain { password.to_string() } else { format!("\"{password}\"") }
}

/**
 * `USER/password@database`, sent only through stdin.
 */
pub fn user_logon(connection: &Connection, password: Option<&Secret>, label: &str) -> Result<Secret> {
    let user = validate::identifier(&connection.user, &format!("{label} username"))?;
    ensure!(user != "SYS", "{label} username cannot be SYS. Use another user.");
    let password = password.map(Secret::expose).unwrap_or_default();
    validate::password(password, &format!("{label} user password"))?;
    let target = connect_target(connection).map_err(|error| anyhow!("{label} connection: {error}"))?;
    Ok(Secret::new(format!("{user}/{}@{target}", quoted_password(password))))
}

/**
 * SYSDBA logon by Windows authentication, or as SYS with a password.
 */
pub fn admin_logon(uses_password: bool, connection: &Connection, password: Option<&Secret>) -> Result<Secret> {
    if !uses_password {
        return Ok(Secret::new("/ AS SYSDBA"));
    }
    let password = password.map(Secret::expose).unwrap_or_default();
    validate::password(password, "SYS password")?;
    let target = connect_target(connection).map_err(|error| anyhow!("Admin connection: {error}"))?;
    Ok(Secret::new(format!("SYS/{}@{target} AS SYSDBA", quoted_password(password))))
}

const ERROR_CODES: &[&str] = &["ORA-", "SP2-", "PLS-", "TNS-", "IMP-", "EXP-", "LRM-"];
/**
 * Password expiry notices. The logon itself worked.
 */
const NOTICES: &[&str] = &["ORA-28002", "ORA-28011"];

/**
 * Whether a line starts with an Oracle error code. Password expiry notices do not count.
 */
pub fn is_error(line: &str) -> bool {
    let line = line.trim_start();
    ERROR_CODES.iter().any(|code| line.starts_with(code)) && !NOTICES.iter().any(|code| line.starts_with(code))
}

/**
 * The first error in the output, joined with the ORA- line that explains it.
 */
fn first_error(lines: &[String]) -> Option<String> {
    let mut errors = lines.iter().filter(|line| is_error(line)).map(|line| line.trim().to_string());
    let first = errors.next()?;
    match errors.next() {
        Some(second) if !first.starts_with("ORA-") && second.starts_with("ORA-") => Some(format!("{first} {second}")),
        _ => Some(first),
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Good,
    Warning(String),
    Failed(String),
}

/**
 * Judge imp.exe or exp.exe by its exit code and its final message together.
 */
pub fn judge(outcome: &Outcome) -> Verdict {
    let error = first_error(&outcome.lines);
    let last = outcome
        .lines
        .iter()
        .rev()
        .map(|line| line.to_ascii_lowercase())
        .find(|line| line.contains("import terminated") || line.contains("export terminated"));
    let code = outcome.code.map_or("none".to_string(), |code| code.to_string());
    match last {
        Some(line) if line.contains("unsuccessfully") => {
            Verdict::Failed(error.unwrap_or_else(|| "The tool ended unsuccessfully.".into()))
        }
        Some(line) if line.contains("with warnings") => {
            Verdict::Warning(error.unwrap_or_else(|| "The tool ended with warnings.".into()))
        }
        Some(_) if outcome.code == Some(0) => Verdict::Good,
        None if outcome.code == Some(0) => {
            Verdict::Warning("The tool did not print its final message. Check the log.".into())
        }
        _ => Verdict::Failed(error.unwrap_or_else(|| format!("The tool stopped with exit code {code}."))),
    }
}

const END_MARKER: &str = "ORAFLOW_END";

pub struct SqlOutcome {
    pub lines: Vec<String>,
    pub cancelled: bool,
    /**
     * Why the script counts as failed, if it does.
     */
    pub error: Option<String>,
}

impl SqlOutcome {
    /**
     * Values printed as `ORAFLOW_<key>=value`.
     */
    pub fn values<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.lines
            .iter()
            .filter_map(move |line| line.trim().strip_prefix("ORAFLOW_")?.strip_prefix(key)?.strip_prefix('='))
    }

    /**
     * The first value printed for `key`, or an empty string.
     */
    pub fn value(&self, key: &str) -> String {
        self.values(key).next().unwrap_or_default().to_string()
    }

    /**
     * The last lines SQL*Plus printed, for a message about an unexpected answer.
     */
    pub fn tail(&self) -> String {
        let lines = self.lines.iter().map(|line| line.trim());
        let lines: Vec<_> = lines.filter(|line| !line.is_empty() && *line != END_MARKER).collect();
        lines[lines.len().saturating_sub(3)..].join(" ")
    }

    /**
     * Turn a failed script into an error.
     */
    pub fn into_result(self) -> Result<Self> {
        match &self.error {
            Some(error) => bail!("{error}"),
            None => Ok(self),
        }
    }
}

/**
 * SQL*Plus runs a `login.sql` from its working folder at every logon, so one
 * left beside a task would run as SYSDBA without being confirmed.
 */
pub fn no_login_script(folder: &Path) -> Result<()> {
    let script = folder.join("login.sql");
    ensure!(
        std::fs::symlink_metadata(&script).is_err(),
        "SQL*Plus would also run {} as SYSDBA. Move or rename that file, then try again.",
        script.display()
    );
    Ok(())
}

/**
 * Run a script in SQL*Plus. The logon and the SQL go only through stdin.
 * SERVEROUTPUT is set after the logon, because it belongs to the database session.
 * `restricted` is for this app's own SQL: `login.sql` is not read, and no
 * other script or program can be started.
 */
pub fn run_sql(
    sqlplus: &Path,
    folder: &Path,
    restricted: bool,
    logon: &Secret,
    body: &str,
    timeout: Option<Duration>,
    cancel: &AtomicBool,
) -> Result<SqlOutcome> {
    let script = format!(
        "SET ECHO OFF\nSET DEFINE OFF\nSET VERIFY OFF\nSET HEADING OFF\nSET PAGESIZE 0\n\
         SET LINESIZE 2000\nSET TRIMOUT ON\nSET SQLBLANKLINES ON\n\
         WHENEVER OSERROR EXIT FAILURE ROLLBACK\nWHENEVER SQLERROR EXIT FAILURE ROLLBACK\n\
         CONNECT {}\nSET SERVEROUTPUT ON\n{body}\nPROMPT {END_MARKER}\nEXIT SUCCESS\n",
        logon.expose()
    );
    let outcome = process::run(
        Command::new(sqlplus)
            .args(if restricted { &["-R", "3", "-S", "/nolog"][..] } else { &["-S", "/nolog"] })
            .current_dir(folder)
            .env("NLS_LANG", "AMERICAN_AMERICA.AL32UTF8"),
        Some(Secret::new(script)),
        timeout,
        cancel,
        &mut |_| {},
    )?;
    let finished = outcome.lines.iter().any(|line| line.trim() == END_MARKER);
    let error = if outcome.timed_out {
        Some("The database did not answer in time.".to_string())
    } else if outcome.cancelled {
        Some("Cancelled.".to_string())
    } else if let Some(error) = first_error(&outcome.lines) {
        Some(error)
    } else if !finished || outcome.code != Some(0) {
        Some(
            "The script did not run to its end. End SQL statements with ; and PL/SQL blocks with / on its own line, and do not use EXIT."
                .to_string(),
        )
    } else {
        None
    };
    Ok(SqlOutcome { lines: outcome.lines, cancelled: outcome.cancelled, error })
}

/**
 * Lines of a user's SQL task that are safe to show: result messages and
 * error codes only, so SQL text and query results stay private.
 */
pub fn safe_task_line(line: &str) -> bool {
    const ENDINGS: &[&str] = &[
        "created.",
        "altered.",
        "dropped.",
        "completed.",
        "complete.",
        "succeeded.",
        "inserted.",
        "updated.",
        "deleted.",
        "merged.",
        "truncated.",
        "compilation errors.",
    ];
    let line = line.trim();
    is_error(line)
        || line.starts_with("ERROR at line")
        || (line.split_whitespace().count() <= 7 && ENDINGS.iter().any(|end| line.ends_with(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * A finished process with this exit code and output.
     */
    fn outcome(code: i32, text: &str) -> Outcome {
        Outcome {
            code: Some(code),
            cancelled: false,
            timed_out: false,
            lines: text.lines().map(String::from).collect(),
        }
    }

    /**
     * Exit code and final message must both be good for a run to count as good.
     */
    #[test]
    fn result_needs_exit_code_and_final_message() {
        let good = "Import terminated successfully without warnings.";
        assert_eq!(judge(&outcome(0, good)), Verdict::Good);
        assert!(matches!(judge(&outcome(1, good)), Verdict::Failed(_)));
        assert!(matches!(judge(&outcome(0, "")), Verdict::Warning(_)));
        assert!(matches!(judge(&outcome(5, "")), Verdict::Failed(_)));
        let warned = "EXP-00091: x\nExport terminated successfully with warnings.";
        assert_eq!(judge(&outcome(3, warned)), Verdict::Warning("EXP-00091: x".into()));
        let failed = "IMP-00058: ORACLE error 1017\nORA-01017: denied\nImport terminated unsuccessfully";
        assert_eq!(
            judge(&outcome(0, failed)),
            Verdict::Failed("IMP-00058: ORACLE error 1017 ORA-01017: denied".into())
        );
    }

    /**
     * Logon strings are built for Service Name, SID and SYSDBA, and SYS is refused as a normal user.
     */
    #[test]
    fn logon_strings() {
        let mut c = Connection { user: "hr".into(), host: "db".into(), database: "ORCL".into(), ..Default::default() };
        let pw = Secret::new("Abc1");
        assert_eq!(user_logon(&c, Some(&pw), "Import").unwrap().expose(), "HR/Abc1@//db:1521/ORCL");
        c.by_sid = true;
        let odd = Secret::new("a@b/c");
        let text = user_logon(&c, Some(&odd), "Import").unwrap();
        assert!(text.expose().starts_with("HR/\"a@b/c\"@(DESCRIPTION="));
        assert!(text.expose().contains("(SID=ORCL)"));
        assert!(user_logon(&c, None, "Import").is_err());
        c.user = "SYS".into();
        assert!(user_logon(&c, Some(&pw), "Import").is_err());
        assert_eq!(admin_logon(false, &c, None).unwrap().expose(), "/ AS SYSDBA");
        assert!(admin_logon(true, &c, None).is_err());
    }

    /**
     * SQL text stays private while result messages and errors are shown.
     */
    #[test]
    fn only_result_lines_of_a_task_are_shown() {
        assert!(safe_task_line("PL/SQL procedure successfully completed."));
        assert!(safe_task_line("ORA-00942: table or view does not exist"));
        assert!(!safe_task_line("UPDATE users SET pin = 1234"));
        assert!(!is_error("ORA-28002: the password will expire within 7 days"));
        assert_eq!(release("11.02.00"), release("11.2.0.4.0"));
    }

    /**
     * A `login.sql` in the task folder stops the run.
     */
    #[test]
    fn a_login_script_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(no_login_script(dir.path()).is_ok());
        std::fs::write(dir.path().join("LOGIN.SQL"), "").unwrap();
        assert!(no_login_script(dir.path()).is_err());
    }

    /**
     * Only a real program with the expected name is accepted.
     */
    #[test]
    fn tools_are_checked_before_use() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("imp.exe");
        std::fs::write(&exe, "text").unwrap();
        assert!(Tool::Imp.check(&exe).is_err());
        std::fs::write(&exe, "MZ..").unwrap();
        assert!(Tool::Imp.check(&exe).is_ok() && Tool::Exp.check(&exe).is_err());
        assert_eq!(Tool::Imp.find_in(dir.path().as_os_str()), Some(exe));
    }
}
