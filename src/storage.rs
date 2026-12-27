use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use zeroize::Zeroizing;

use crate::model::Settings;
use crate::protect;

#[derive(Debug, Clone)]
pub struct AppPaths {
    /**
     * Holds `oraflow.dat`.
     */
    pub app: PathBuf,
    /**
     * Holds the logs.
     */
    pub root: PathBuf,
}

impl AppPaths {
    /**
     * Settings lie beside the app, logs in `%LOCALAPPDATA%\OraFlow`.
     * `ORAFLOW_DATA_DIR` replaces both.
     */
    pub fn discover() -> Self {
        if let Some(folder) = std::env::var_os("ORAFLOW_DATA_DIR") {
            return Self::in_folder(folder.into());
        }
        let local = std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        let root = local.join("OraFlow");
        let app = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf()));
        Self { app: app.unwrap_or_else(|| root.clone()), root }
    }

    /**
     * Keep settings and logs together in one folder.
     */
    pub fn in_folder(folder: PathBuf) -> Self {
        Self { app: folder.clone(), root: folder }
    }

    /**
     * The folder that holds one log for each run.
     */
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /**
     * The path of `oraflow.dat`.
     */
    fn settings(&self) -> PathBuf {
        self.app.join("oraflow.dat")
    }
}

/**
 * Decrypt and read a settings file, or `None` when that fails.
 */
fn parse(path: &Path) -> Option<Settings> {
    serde_json::from_slice(&protect::decrypt(&fs::read(path).ok()?).ok()?).ok()
}

/**
 * Load settings. A damaged file falls back to its backup, then to defaults;
 * the second value explains what happened.
 */
pub fn load(paths: &AppPaths) -> (Settings, Option<String>) {
    let file = paths.settings();
    let backup = file.with_extension("bak");
    if let Some(settings) = parse(&file) {
        return (settings, None);
    }
    let existed = file.exists();
    match parse(&backup) {
        Some(settings) => {
            (settings, Some("The settings file could not be read, so the last backup was loaded.".into()))
        }
        None if existed => (
            Settings::default(),
            Some(
                "oraflow.dat is damaged or was made on another PC or Windows account, so default settings are in use."
                    .into(),
            ),
        ),
        None => (Settings::default(), None),
    }
}

/**
 * Write to a temporary file, keep the last good file as a backup, then swap.
 */
pub fn save(paths: &AppPaths, settings: &Settings) -> Result<()> {
    fs::create_dir_all(&paths.app).with_context(|| format!("Cannot create {}", paths.app.display()))?;
    let file = paths.settings();
    let temp = file.with_extension("tmp");
    let mut out = File::create(&temp).with_context(|| {
        format!("Cannot write to {}. Move the app to a folder you can write to", paths.app.display())
    })?;
    out.write_all(&protect::encrypt(&Zeroizing::new(serde_json::to_vec(settings)?))?)?;
    out.sync_all()?;
    drop(out);
    if parse(&file).is_some() {
        fs::copy(&file, file.with_extension("bak")).context("Cannot back up the settings file")?;
    }
    fs::rename(&temp, &file).context("Cannot replace the settings file")
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * A damaged file loads its backup, and saving again keeps the good backup.
     */
    #[test]
    fn damaged_settings_fall_back_to_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::in_folder(dir.path().join("data"));
        assert!(load(&paths).1.is_none());
        let mut settings = Settings::default();
        settings.import.to_user = "ONE".into();
        save(&paths, &settings).unwrap();
        settings.import.to_user = "TWO".into();
        save(&paths, &settings).unwrap();
        assert_eq!(load(&paths).0.import.to_user, "TWO");
        fs::write(paths.settings(), "{broken").unwrap();
        let (loaded, warning) = load(&paths);
        assert_eq!(loaded.import.to_user, "ONE");
        assert!(warning.is_some());
        save(&paths, &loaded).unwrap();
        assert_eq!(parse(&paths.settings().with_extension("bak")).unwrap().import.to_user, "ONE");
    }
}
