use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub tools: Tools,
    pub admin_uses_password: bool,
    pub admin: Connection,
    pub import_connection: Connection,
    pub export_connection: Connection,
    pub export_uses_import_connection: bool,
    pub import: ImportForm,
    pub export: ExportForm,
    pub tasks: Vec<SqlTask>,
}

impl Settings {
    /**
     * The connection exp.exe uses, which can be shared with import.
     */
    pub fn export_source(&self) -> &Connection {
        if self.export_uses_import_connection { &self.import_connection } else { &self.export_connection }
    }

    /**
     * The SQL tasks that are turned on, in run order.
     */
    pub fn enabled_tasks(&self) -> Vec<SqlTask> {
        self.tasks.iter().filter(|task| task.enabled).cloned().collect()
    }
}

/**
 * Paths picked by the user. `None` means "use the copy found on PATH".
 */
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Tools {
    pub imp: Option<PathBuf>,
    pub exp: Option<PathBuf>,
    pub sqlplus: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub user: String,
    pub host: String,
    pub port: String,
    pub by_sid: bool,
    pub database: String,
}

impl Default for Connection {
    /**
     * An empty connection on the usual Oracle port.
     */
    fn default() -> Self {
        Self { user: String::new(), host: String::new(), port: "1521".into(), by_sid: false, database: String::new() }
    }
}

impl Connection {
    /**
     * Host, port and database on one line, for display.
     */
    pub fn label(&self) -> String {
        if self.host.trim().is_empty() {
            return "Not set".into();
        }
        format!("{}:{} / {}", self.host.trim(), self.port.trim(), self.database.trim())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Mode {
    Full,
    #[default]
    Schema,
    Tables,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Strategy {
    #[default]
    SameExisting,
    AnotherExisting,
    CreateNew,
    DropRecreate,
}

impl Strategy {
    /**
     * Whether this choice creates the target user.
     */
    pub fn creates(self) -> bool {
        matches!(self, Self::CreateNew | Self::DropRecreate)
    }

    /**
     * Whether this choice drops the target user first.
     */
    pub fn drops(self) -> bool {
        self == Self::DropRecreate
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportForm {
    /**
     * Never saved. The user picks the file for every import.
     */
    #[serde(skip)]
    pub dump: String,
    pub mode: Mode,
    pub tables: String,
    pub from_user: String,
    pub to_user: String,
    /**
     * For a user the import creates. The user chose to keep it in the settings file.
     */
    pub new_user_password: String,
    pub strategy: Strategy,
    pub kill_sessions: bool,
    pub grant_roles: bool,
    pub roles: String,
    pub grant_dba: bool,
    pub default_tablespace: String,
    pub temp_tablespace: String,
    pub quota: String,
    pub ignore: bool,
    pub destroy: bool,
    pub commit: bool,
    pub show: bool,
    pub compile: bool,
    pub buffer: String,
    pub feedback: String,
    pub log: String,
    pub extra: String,
}

impl Default for ImportForm {
    /**
     * The import options a new user starts with.
     */
    fn default() -> Self {
        Self {
            dump: String::new(),
            mode: Mode::Schema,
            tables: String::new(),
            from_user: String::new(),
            to_user: String::new(),
            new_user_password: String::new(),
            strategy: Strategy::SameExisting,
            kill_sessions: false,
            grant_roles: false,
            roles: "CONNECT, RESOURCE".into(),
            grant_dba: false,
            default_tablespace: String::new(),
            temp_tablespace: String::new(),
            quota: String::new(),
            ignore: false,
            destroy: false,
            commit: false,
            show: false,
            compile: true,
            buffer: String::new(),
            feedback: String::new(),
            log: String::new(),
            extra: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Statistics {
    #[default]
    None,
    Estimate,
    Compute,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportForm {
    pub mode: Mode,
    pub owners: String,
    pub tables: String,
    /**
     * Last used folder. The file name is suggested again for every run.
     */
    pub folder: String,
    #[serde(skip)]
    pub path: String,
    /**
     * Start of the suggested file name. Empty uses the schema.
     */
    pub prefix: String,
    pub rows: bool,
    pub indexes: bool,
    pub constraints: bool,
    pub grants: bool,
    pub triggers: bool,
    pub consistent: bool,
    pub compress: bool,
    pub statistics: Statistics,
    pub direct: bool,
    pub buffer: String,
    pub feedback: String,
    pub query: String,
    pub file_size: String,
    pub log: String,
    pub extra: String,
}

impl Default for ExportForm {
    /**
     * The export options a new user starts with.
     */
    fn default() -> Self {
        Self {
            mode: Mode::Schema,
            owners: String::new(),
            tables: String::new(),
            folder: String::new(),
            path: String::new(),
            prefix: String::new(),
            rows: true,
            indexes: true,
            constraints: true,
            grants: true,
            triggers: true,
            consistent: true,
            compress: false,
            statistics: Statistics::None,
            direct: false,
            buffer: String::new(),
            feedback: String::new(),
            query: String::new(),
            file_size: String::new(),
            log: String::new(),
            extra: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlTask {
    pub name: String,
    pub source: SqlSource,
    pub enabled: bool,
    pub stop_on_failure: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SqlSource {
    Inline(String),
    File(PathBuf),
}
