use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail, ensure};

const RESERVED: &[&str] = &[
    "ALTER",
    "AND",
    "AS",
    "BY",
    "COMMIT",
    "CREATE",
    "DELETE",
    "DROP",
    "EXIT",
    "FROM",
    "GRANT",
    "IDENTIFIED",
    "INSERT",
    "NOT",
    "NULL",
    "ON",
    "OR",
    "REVOKE",
    "ROLLBACK",
    "SELECT",
    "SESSION",
    "TABLE",
    "TO",
    "UPDATE",
    "USER",
    "WHERE",
];

/**
 * Accounts Oracle itself depends on. They are never dropped or disconnected.
 */
const SYSTEM_USERS: &[&str] = &[
    "ANONYMOUS",
    "APPQOSSYS",
    "AUDSYS",
    "CTXSYS",
    "DBSFWUSER",
    "DBSNMP",
    "DGPDB_INT",
    "DIP",
    "DMSYS",
    "DVF",
    "DVSYS",
    "EXFSYS",
    "GGSYS",
    "LBACSYS",
    "MDDATA",
    "MDSYS",
    "MGMT_VIEW",
    "OJVMSYS",
    "OLAPSYS",
    "ORACLE_OCM",
    "ORDDATA",
    "ORDPLUGINS",
    "ORDSYS",
    "OUTLN",
    "OWBSYS",
    "OWBSYS_AUDIT",
    "PUBLIC",
    "REMOTE_SCHEDULER_AGENT",
    "SI_INFORMTN_SCHEMA",
    "SYS",
    "SYS$UMF",
    "SYSBACKUP",
    "SYSDG",
    "SYSKM",
    "SYSMAN",
    "SYSRAC",
    "SYSTEM",
    "TSMSYS",
    "VECSYS",
    "WKPROXY",
    "WKSYS",
    "WK_TEST",
    "WMSYS",
    "XDB",
    "XS$NULL",
];
const SYSTEM_PREFIXES: &[&str] = &["APEX_", "C##", "FLOWS_", "GSM", "SPATIAL_"];

/**
 * Upper-case an unquoted Oracle name, or explain why it is not one.
 */
pub fn identifier(raw: &str, label: &str) -> Result<String> {
    let name = raw.trim().to_ascii_uppercase();
    ensure!(!name.is_empty(), "{label} is required.");
    ensure!(name.len() <= 30, "{label} must be 30 characters or fewer.");
    ensure!(
        name.starts_with(|c: char| c.is_ascii_uppercase())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_$#".contains(c)),
        "{label} must start with a letter and use only letters, digits, _, $ and #."
    );
    ensure!(!RESERVED.contains(&name.as_str()), "{label} cannot be the SQL word {name}.");
    Ok(name)
}

/**
 * Whether Oracle itself owns this account.
 */
pub fn is_system_user(name: &str) -> bool {
    SYSTEM_USERS.contains(&name) || SYSTEM_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/**
 * Split a list at commas, semicolons, spaces and line breaks.
 */
fn split_list(raw: &str) -> Vec<&str> {
    raw.split([',', ';', '\n', '\r', '\t', ' ']).filter(|item| !item.is_empty()).collect()
}

/**
 * Check a list of names and drop repeated ones.
 */
pub fn identifier_list(raw: &str, label: &str) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for item in split_list(raw) {
        let name = identifier(item, label)?;
        if !names.contains(&name) {
            names.push(name);
        }
    }
    ensure!(!names.is_empty(), "{label}: enter at least one name.");
    Ok(names)
}

/**
 * Parse `SCHEMA.TABLE, SCHEMA.TABLE`.
 */
pub fn table_list(raw: &str) -> Result<Vec<(String, String)>> {
    let mut tables = Vec::new();
    for item in split_list(raw) {
        let (owner, table) = item.split_once('.').ok_or_else(|| anyhow!("Write each table as SCHEMA.TABLE: {item}"))?;
        let pair = (identifier(owner, "Schema")?, identifier(table, "Table")?);
        if !tables.contains(&pair) {
            tables.push(pair);
        }
    }
    ensure!(!tables.is_empty(), "Enter at least one table.");
    Ok(tables)
}

/**
 * Refuse a password that could end its quotes or its line in a script.
 */
pub fn password(raw: &str, label: &str) -> Result<()> {
    ensure!(!raw.is_empty(), "{label} is required.");
    ensure!(raw.len() <= 128, "{label} must be 128 characters or fewer.");
    ensure!(!raw.chars().any(|c| c.is_control() || c == '"'), "{label} cannot contain a double quote or a line break.");
    Ok(())
}

/**
 * Check a host name or an IP address.
 */
pub fn host(raw: &str) -> Result<String> {
    let host = raw.trim();
    ensure!(!host.is_empty(), "Host is required.");
    ensure!(
        host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:[]".contains(c)),
        "Host may use only letters, digits, dots, hyphens or an IPv6 address."
    );
    Ok(host.to_string())
}

/**
 * Check a port number.
 */
pub fn port(raw: &str) -> Result<u16> {
    match raw.trim().parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => bail!("Port must be a number between 1 and 65535."),
    }
}

/**
 * Check a SID or Service Name.
 */
pub fn database_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    ensure!(!name.is_empty(), "SID or Service Name is required.");
    ensure!(
        name.len() <= 128
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-$#".contains(c)),
        "SID or Service Name has characters that are not allowed."
    );
    Ok(name.to_string())
}

/**
 * Check a tablespace quota: `UNLIMITED` or a size.
 */
pub fn quota(raw: &str) -> Result<String> {
    let quota = raw.trim().to_ascii_uppercase();
    if quota == "UNLIMITED" {
        return Ok(quota);
    }
    let digits = quota.strip_suffix(['K', 'M', 'G', 'T']).unwrap_or(&quota);
    ensure!(
        !digits.is_empty() && digits.len() <= 12 && digits.chars().all(|c| c.is_ascii_digit()),
        "Quota must be UNLIMITED or a size such as 500M or 2G."
    );
    Ok(quota)
}

/**
 * An optional whole number in range; empty means "not set".
 */
pub fn number(raw: &str, label: &str, max: u64) -> Result<Option<u64>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<u64>() {
        Ok(value) if (1..=max).contains(&value) => Ok(Some(value)),
        _ => bail!("{label} must be a whole number from 1 to {max}."),
    }
}

/**
 * `KEY=VALUE` pairs, limited to keys that this app does not manage itself.
 */
pub fn extra_parameters(raw: &str, allowed: &[&str]) -> Result<Vec<String>> {
    raw.split_whitespace()
        .map(|item| {
            let (key, value) =
                item.split_once('=').ok_or_else(|| anyhow!("Write extra parameters as KEY=VALUE: {item}"))?;
            let key = key.to_ascii_uppercase();
            ensure!(allowed.contains(&key.as_str()), "{key} cannot be set here. Allowed: {}.", allowed.join(", "));
            ensure!(
                !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)),
                "{key} has a value that is not allowed."
            );
            Ok(format!("{key}={value}"))
        })
        .collect()
}

/**
 * A path that can be written inside quotes in an Oracle parameter file.
 */
pub fn oracle_path(path: &Path, label: &str) -> Result<String> {
    let text = path.to_str().unwrap_or_default();
    ensure!(!text.is_empty(), "{label} is required.");
    ensure!(
        text.is_ascii() && !text.chars().any(|c| c.is_control() || c == '"' || c == '\''),
        "{label}: use a path with only English letters, digits and common symbols. The classic Oracle tools may misread other characters."
    );
    ensure!(path.is_absolute(), "{label}: enter a full path, such as D:\\Dumps.");
    Ok(text.to_string())
}

/**
 * Whether the path ends in this extension, in any letter case.
 */
fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/**
 * Make sure a file has the right type, can be opened and is not empty. Returns its size.
 */
fn readable(path: &Path, label: &str, extension: &str) -> Result<u64> {
    ensure!(path.is_file(), "{label} was not found: {}", path.display());
    ensure!(has_extension(path, extension), "{label} must be a .{extension} file.");
    let size = fs::File::open(path)
        .and_then(|file| file.metadata())
        .map_err(|error| anyhow!("{label} cannot be read: {error}"))?
        .len();
    ensure!(size > 0, "{label} is empty: {}", path.display());
    Ok(size)
}

/**
 * Check a dump file and return its size.
 */
pub fn dump_file(path: &Path) -> Result<u64> {
    readable(path, "Dump file", "dmp")
}

/**
 * Check a SQL script file.
 */
pub fn sql_file(path: &Path) -> Result<()> {
    readable(path, "SQL file", "sql").map(|_| ())
}

/**
 * A plain `.dmp` file name without any folder part.
 */
pub fn dump_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    ensure!(!name.is_empty(), "File name is required.");
    ensure!(
        name.is_ascii()
            && !name.starts_with('.')
            && !name.chars().any(|c| c.is_control() || "<>:\"/\\|?*'%".contains(c)),
        "File name has characters that are not allowed."
    );
    ensure!(has_extension(Path::new(name), "dmp"), "File name must end in .dmp.");
    Ok(name.to_string())
}

/**
 * Parts of a dump that was split with FILESIZE: `x.dmp`, `x_02.dmp`, ...
 */
pub fn part_path(first: &Path, number: usize) -> PathBuf {
    if number < 2 {
        return first.to_path_buf();
    }
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    first.with_file_name(format!("{stem}_{number:02}.dmp"))
}

/**
 * The first file of a dump and every numbered part that follows it.
 */
pub fn existing_parts(first: &Path) -> Vec<PathBuf> {
    let mut parts = vec![first.to_path_buf()];
    while part_path(first, parts.len() + 1).is_file() {
        parts.push(part_path(first, parts.len() + 1));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Names with spaces, quotes or SQL words never pass, and system accounts are known.
     */
    #[test]
    fn names_that_could_change_sql_are_refused() {
        assert_eq!(identifier(" hr_test ", "User").unwrap(), "HR_TEST");
        for bad in ["", "1A", "A B", "A;DROP", "A'", "A\"", "drop", "\u{995}", &"A".repeat(31)] {
            assert!(identifier(bad, "User").is_err(), "{bad}");
        }
        assert!(is_system_user("SYS") && is_system_user("C##X") && !is_system_user("HR"));
        for name in ["APPQOSSYS", "DIP", "ORACLE_OCM", "GSMUSER", "FLOWS_FILES"] {
            assert!(is_system_user(name), "{name}");
        }
        assert_eq!(identifier_list("a, b a", "X").unwrap(), ["A", "B"]);
        assert_eq!(table_list("hr.emp").unwrap(), [("HR".into(), "EMP".into())]);
        assert!(table_list("emp").is_err() && table_list("").is_err());
    }

    /**
     * Hosts, ports, quotas, passwords and extra parameters accept only safe values.
     */
    #[test]
    fn connection_and_option_values_are_checked() {
        assert!(host("db-1.local").is_ok() && host("a/b").is_err() && host("").is_err());
        assert!(port("1521").is_ok() && port("0").is_err() && port("70000").is_err());
        assert!(database_name("ORCL.x").is_ok() && database_name("a@b").is_err());
        assert!(quota("2g").is_ok() && quota("unlimited").is_ok() && quota("2X").is_err());
        assert!(password("a b@/", "P").is_ok() && password("a\"b", "P").is_err());
        assert!(password("a\nb", "P").is_err() && password("", "P").is_err());
        assert_eq!(number("", "N", 9).unwrap(), None);
        assert!(number("10", "N", 9).is_err());
        assert!(extra_parameters("resumable=Y", &["RESUMABLE"]).is_ok());
        assert!(extra_parameters("USERID=a/b", &["RESUMABLE"]).is_err());
        assert!(extra_parameters("RESUMABLE=(a)", &["RESUMABLE"]).is_err());
    }

    /**
     * Missing, empty and wrongly named files are refused.
     */
    #[test]
    fn dump_files_and_names_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.dmp");
        assert!(dump_file(&file).is_err());
        fs::write(&file, "").unwrap();
        assert!(dump_file(&file).unwrap_err().to_string().contains("empty"));
        fs::write(&file, "abc").unwrap();
        assert_eq!(dump_file(&file).unwrap(), 3);
        fs::write(part_path(&file, 2), "x").unwrap();
        assert_eq!(existing_parts(&file).len(), 2);
        let text = dir.path().join("a.txt");
        fs::write(&text, "x").unwrap();
        assert!(dump_file(&text).is_err());
        assert!(dump_name("a.dmp").is_ok());
        for bad in ["a.txt", "..\\a.dmp", "a/b.dmp", "a:b.dmp", ".dmp", ""] {
            assert!(dump_name(bad).is_err(), "{bad}");
        }
    }
}
