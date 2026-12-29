use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

use super::import::log_parameter;
use super::{COMPLETE, CONFIGURATION, Job, PROBE_TIMEOUT, PlannedStep, Probe, Runner, Stop, TOOLS, probe_sql};
use crate::model::{ExportForm, Mode, Settings, Statistics};
use crate::oracle::{self, Tool};
use crate::secret::Secret;
use crate::validate;

const OUTPUT: &str = "Check folder, name and space";
const CONNECTION: &str = "Test export connection";
const PRIVILEGES: &str = "Check export privileges";
const EXPORT: &str = "Run exp.exe";
const VERIFY: &str = "Verify dump file";

const FULL_ROLES: &[&str] = &["DBA", "EXP_FULL_DATABASE"];
const EXTRA: &[&str] =
    &["FLASHBACK_SCN", "OBJECT_CONSISTENT", "RECORDLENGTH", "RESUMABLE", "RESUMABLE_NAME", "RESUMABLE_TIMEOUT"];
/**
 * Names given to exp.exe for a split dump. It creates only what it needs.
 */
const MAX_PARTS: usize = 20;

/**
 * The steps of an export. All of them always run.
 */
pub fn plan(_: &Settings) -> Vec<PlannedStep> {
    [CONFIGURATION, TOOLS, OUTPUT, CONNECTION, PRIVILEGES, EXPORT, VERIFY, COMPLETE].map(PlannedStep::new).to_vec()
}

/**
 * `PREFIX_YYYYMMDD_HHMM.dmp` in the last used folder. Without a prefix the name starts with the schema.
 * Characters that do not belong in a file name are left out.
 */
pub fn suggested_path(form: &ExportForm) -> String {
    let first = match form.mode {
        Mode::Full => "FULL".to_string(),
        Mode::Schema => {
            validate::identifier_list(&form.owners, "Schema").map(|names| names[0].clone()).unwrap_or_default()
        }
        Mode::Tables => validate::table_list(&form.tables).map(|tables| tables[0].0.clone()).unwrap_or_default(),
    };
    let clean = |text: &str| -> String {
        text.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect()
    };
    let name = [clean(&form.prefix), clean(&first)].into_iter().find(|name| !name.is_empty());
    let name = name.unwrap_or_else(|| "EXPORT".to_string());
    let file = format!("{name}_{}.dmp", chrono::Local::now().format("%Y%m%d_%H%M"));
    if form.folder.is_empty() { file } else { Path::new(&form.folder).join(file).display().to_string() }
}

/**
 * Free and total bytes for the drive that holds `folder`.
 *
 * The `unsafe` call is sound because the path ends with a zero and both numbers outlive it.
 */
pub fn disk_space(folder: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    if !folder.is_absolute() {
        return None;
    }
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some((free, total))
}

/**
 * Delete the files a failed export left behind.
 */
pub fn delete_incomplete(files: &[PathBuf]) -> Result<()> {
    for file in files {
        fs::remove_file(file).with_context(|| format!("Cannot delete {}", file.display()))?;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Checked {
    owners: Vec<String>,
    tables: Vec<(String, String)>,
    parameters: Vec<String>,
    split: bool,
}

/**
 * Check every option and build the exp.exe parameters. Quotes keep a # from starting a comment.
 */
pub(super) fn check(job: &Job) -> Result<Checked> {
    let form = &job.settings.export;
    let path = Path::new(form.path.trim());
    validate::oracle_path(path, "Save dump file as")?;
    validate::dump_name(path.file_name().and_then(|name| name.to_str()).unwrap_or_default())?;
    logon(job)?;
    let mut checked = Checked::default();
    let mut parameters = Vec::new();
    let name = |text: &str| if text.contains('#') { format!("\"{text}\"") } else { text.to_string() };
    match form.mode {
        Mode::Full => parameters.push("FULL=Y".to_string()),
        Mode::Schema => {
            checked.owners = validate::identifier_list(&form.owners, "Schemas to export")?;
            let owners: Vec<_> = checked.owners.iter().map(|owner| name(owner)).collect();
            parameters.push(format!("OWNER=({})", owners.join(",")));
        }
        Mode::Tables => {
            checked.tables = validate::table_list(&form.tables)?;
            let tables: Vec<_> =
                checked.tables.iter().map(|(owner, table)| name(&format!("{owner}.{table}"))).collect();
            parameters.push(format!("TABLES=({})", tables.join(",")));
            for (owner, _) in &checked.tables {
                if !checked.owners.contains(owner) {
                    checked.owners.push(owner.clone());
                }
            }
        }
    }
    for (key, on) in [
        ("ROWS", form.rows),
        ("INDEXES", form.indexes),
        ("CONSTRAINTS", form.constraints),
        ("GRANTS", form.grants),
        ("TRIGGERS", form.triggers),
        ("CONSISTENT", form.consistent),
        ("COMPRESS", form.compress),
        ("DIRECT", form.direct),
    ] {
        parameters.push(format!("{key}={}", if on { "Y" } else { "N" }));
    }
    parameters.push(format!(
        "STATISTICS={}",
        match form.statistics {
            Statistics::None => "NONE",
            Statistics::Estimate => "ESTIMATE",
            Statistics::Compute => "COMPUTE",
        }
    ));
    if let Some(value) = validate::number(&form.buffer, "Buffer size", 100_000_000)? {
        parameters.push(format!("BUFFER={value}"));
    }
    if let Some(value) = validate::number(&form.feedback, "Progress rows", 1_000_000_000)? {
        parameters.push(format!("FEEDBACK={value}"));
    }
    let query = form.query.trim();
    if !query.is_empty() {
        ensure!(form.mode == Mode::Tables, "QUERY can be used only with Selected tables.");
        ensure!(!form.direct, "QUERY cannot be used with DIRECT.");
        ensure!(
            query.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("WHERE "))
                && query.is_ascii()
                && !query.chars().any(|c| c.is_control() || c == '"' || c == ';'),
            "QUERY must start with WHERE and cannot contain a double quote, a semicolon or a line break."
        );
        parameters.push(format!("QUERY=\"{query}\""));
    }
    let size = form.file_size.trim().to_ascii_uppercase();
    if !size.is_empty() {
        let digits = size.trim_end_matches(['B', 'K', 'M', 'G']);
        ensure!(
            digits.parse::<u32>().is_ok_and(|n| n > 0)
                && ["", "B", "K", "KB", "M", "MB", "G", "GB"].contains(&&size[digits.len()..]),
            "FILESIZE must be a size such as 500MB or 2GB."
        );
        checked.split = true;
        parameters.push(format!("FILESIZE={size}"));
    }
    if !form.log.trim().is_empty() {
        parameters.push(log_parameter(&form.log)?);
    }
    parameters.extend(validate::extra_parameters(&form.extra, EXTRA)?);
    checked.parameters = parameters;
    Ok(checked)
}

/**
 * Run the export. After a failure, list the files this run made; an empty reserved file is removed.
 */
pub fn run(r: &mut Runner) -> Result<(), Stop> {
    let mut created = Vec::new();
    let result = steps(r, &mut created);
    if result.is_err() {
        for file in created {
            let empty = file.metadata().is_ok_and(|info| info.len() == 0);
            if !(empty && fs::remove_file(&file).is_ok()) && file.exists() {
                r.incomplete.push(file);
            }
        }
    }
    result
}

/**
 * Run each step in order. `created` holds only files this run made, so only they may be deleted.
 *
 * The dump file is created empty first, which proves the folder is writable and the name is free.
 */
fn steps(r: &mut Runner, created: &mut Vec<PathBuf>) -> Result<(), Stop> {
    let settings = &r.job.settings;
    let form = &settings.export;
    let path = PathBuf::from(form.path.trim());

    let mut checked = r.step(CONFIGURATION, |r| check(r.job))?;
    let version = r.step(TOOLS, |r| r.resolve_tools(&[Tool::Exp, Tool::SqlPlus]))?;
    r.step(OUTPUT, |r| {
        let folder = path.parent().context("Pick a folder for the dump file.")?;
        ensure!(folder.is_dir(), "The folder does not exist: {}", folder.display());
        let parts = if checked.split { MAX_PARTS } else { 1 };
        let files: Vec<_> = (1..=parts).map(|number| validate::part_path(&path, number)).collect();
        if let Some(existing) = files.iter().find(|file| file.exists()) {
            bail!("{} already exists. It was not changed. Pick another file name.", existing.display());
        }
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .with_context(|| format!("Cannot write to {}", folder.display()))?;
        created.push(path.clone());
        match disk_space(folder) {
            Some((free, _)) => {
                r.line(&format!("Free space: {}", size_text(free)));
                if free < r.job.low_space {
                    r.warn(format!("Only {} is free on this drive. The export may not fit.", size_text(free)));
                }
            }
            None => r.warn("The free disk space could not be read."),
        }
        let names: Vec<_> = files.iter().map(|file| format!("\"{}\"", file.display())).collect();
        checked.parameters.insert(0, format!("FILE=({})", names.join(",")));
        Ok(())
    })?;
    let probe = r.step(CONNECTION, |r| {
        let owners: Vec<&str> = checked.owners.iter().map(String::as_str).collect();
        let logon = logon(r.job)?;
        let probe = Probe::read(&r.own_sql(&logon, &probe_sql(FULL_ROLES, &owners), Some(PROBE_TIMEOUT))?)?;
        r.check_release(Tool::Exp, &version, &probe.version);
        Ok(probe)
    })?;
    r.step(PRIVILEGES, |r| {
        let user = settings.export_source().user.trim().to_ascii_uppercase();
        if form.mode == Mode::Full {
            ensure!(probe.full_role, "A full export needs an export user with the EXP_FULL_DATABASE or DBA role.");
        }
        for owner in &checked.owners {
            ensure!(probe.users.contains(owner), "Schema {owner} does not exist in this database.");
            ensure!(
                probe.full_role || *owner == user,
                "{user} may not export {owner}. This needs the EXP_FULL_DATABASE or DBA role."
            );
        }
        check_tables(r, &checked)
    })?;
    let exported = r.step(EXPORT, |r| {
        let logon = logon(r.job)?;
        r.oracle_tool(Tool::Exp, &checked.parameters, logon)
    });
    if checked.split {
        *created = validate::existing_parts(&path);
    }
    exported?;
    r.step(VERIFY, |r| {
        for file in created.iter() {
            let size = file.metadata().with_context(|| format!("{} was not created.", file.display()))?.len();
            ensure!(size > 0, "{} is empty.", file.display());
            r.line(&format!("{}, {}", file.display(), size_text(size)));
        }
        Ok(())
    })?;
    r.step(COMPLETE, |r| {
        r.dump = created.clone();
        Ok(())
    })
}

/**
 * The logon of the export user.
 */
fn logon(job: &Job) -> Result<Secret> {
    let settings = &job.settings;
    let password = if settings.export_uses_import_connection { &job.passwords.import } else { &job.passwords.export };
    oracle::user_logon(settings.export_source(), password.as_ref(), "Export")
}

/**
 * Check that chosen tables exist, and name empty tables exp.exe may skip.
 * Databases before 11.2 do not know SEGMENT_CREATED and answer ORA-00904, which is ignored.
 */
fn check_tables(r: &mut Runner, checked: &Checked) -> Result<()> {
    let mut sql = String::new();
    for (owner, table) in &checked.tables {
        sql.push_str(&format!(
            "SELECT 'ORAFLOW_TABLE=' || owner || '.' || table_name FROM all_tables WHERE owner = '{owner}' AND table_name = '{table}';\n"
        ));
    }
    let mut filter = String::new();
    if !checked.owners.is_empty() {
        let owners: Vec<_> = checked.owners.iter().map(|owner| format!("''{owner}''")).collect();
        filter = format!(" AND owner IN ({})", owners.join(","));
    }
    sql.push_str(&format!(
        "DECLARE\n  TYPE t IS REF CURSOR;\n  c t;\n  v VARCHAR2(300);\nBEGIN\n\
         \x20 OPEN c FOR 'SELECT owner || ''.'' || table_name FROM all_tables WHERE segment_created = ''NO'' AND temporary = ''N'' AND partitioned = ''NO''{filter}';\n\
         \x20 LOOP\n    FETCH c INTO v;\n    EXIT WHEN c%NOTFOUND;\n    DBMS_OUTPUT.PUT_LINE('ORAFLOW_EMPTY=' || v);\n  END LOOP;\n  CLOSE c;\n\
         EXCEPTION WHEN OTHERS THEN IF SQLCODE <> -904 THEN RAISE; END IF;\nEND;\n/"
    ));
    let logon = logon(r.job)?;
    let outcome = r.own_sql(&logon, &sql, None)?;
    let found: Vec<&str> = outcome.values("TABLE").collect();
    for (owner, table) in &checked.tables {
        ensure!(
            found.contains(&format!("{owner}.{table}").as_str()),
            "Table {owner}.{table} does not exist, or the export user cannot see it."
        );
    }
    let empty: Vec<&str> = outcome
        .values("EMPTY")
        .filter(|name| {
            let (owner, table) = name.split_once('.').unwrap_or_default();
            !validate::is_system_user(owner)
                && (checked.tables.is_empty() || checked.tables.iter().any(|(o, t)| o == owner && t == table))
        })
        .collect();
    if !empty.is_empty() {
        let shown = empty.iter().take(10).copied().collect::<Vec<_>>().join(", ");
        let more = if empty.len() > 10 { format!(" and {} more", empty.len() - 10) } else { String::new() };
        r.warn(format!(
            "{} empty tables have no segment, so exp.exe may skip them: {shown}{more}. A DBA can create segments for them with ALTER TABLE ... ALLOCATE EXTENT.",
            empty.len()
        ));
    }
    Ok(())
}

/**
 * A size in KB, MB or GB.
 */
pub fn size_text(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let size = bytes as f64;
    if size >= GB {
        format!("{:.2} GB", size / GB)
    } else if size >= GB / 1024.0 {
        format!("{:.1} MB", size / (GB / 1024.0))
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}
