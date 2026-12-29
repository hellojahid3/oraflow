use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use zeroize::Zeroizing;

use crate::model::Settings;
use crate::profiles::Profiles;
use crate::protect;
use crate::secret::Secret;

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
 * Tells a file with profiles from one made before there were any.
 */
#[derive(serde::Deserialize)]
struct Probe {
    list: Option<serde::de::IgnoredAny>,
}

/**
 * Whether decrypted data comes from version 0.1.0, which had no profiles. `None` when it is damaged.
 */
fn is_old(data: &[u8]) -> Option<bool> {
    serde_json::from_slice::<Probe>(data).ok().map(|probe| probe.list.is_none())
}

/**
 * Bring the passwords that version 0.1.0 kept in Windows Credential Manager into the settings file.
 * `take` reads one of them and `forget` removes it, which happens only after the file is written.
 */
pub fn move_passwords(
    paths: &AppPaths,
    keys: [&str; 3],
    take: impl Fn(&str) -> Result<Option<Secret>>,
    forget: impl Fn(&str),
) -> Result<()> {
    let data = fs::read(paths.settings()).ok().and_then(|data| protect::decrypt(&data).ok());
    if data.and_then(|data| is_old(&data)) != Some(true) {
        return Ok(());
    }
    let mut profiles = load(paths).0;
    let mut moved = Vec::new();
    for (account, key) in keys.into_iter().enumerate() {
        if let Some(password) = take(key)? {
            *profiles.current_mut().passwords.slot(account) = password;
            moved.push(key);
        }
    }
    save(paths, &profiles)?;
    moved.into_iter().for_each(forget);
    Ok(())
}

/**
 * Decrypt and read a settings file, or `None` when that fails.
 * The settings of a file from version 0.1.0 become the first profile.
 */
fn parse(path: &Path) -> Option<Profiles> {
    let data = protect::decrypt(&fs::read(path).ok()?).ok()?;
    if !is_old(&data)? {
        return serde_json::from_slice(&data).ok().filter(Profiles::is_valid);
    }
    serde_json::from_slice::<Settings>(&data).ok().map(Profiles::from)
}

/**
 * Load the profiles. A damaged file falls back to its backup, then to defaults;
 * the second value explains what happened.
 */
pub fn load(paths: &AppPaths) -> (Profiles, Option<String>) {
    let file = paths.settings();
    let backup = file.with_extension("bak");
    if let Some(profiles) = parse(&file) {
        return (profiles, None);
    }
    let existed = file.exists();
    match parse(&backup) {
        Some(profiles) => {
            (profiles, Some("The settings file could not be read, so the last backup was loaded.".into()))
        }
        None if existed => (
            Settings::default().into(),
            Some(
                "oraflow.dat is damaged or was made on another PC or Windows account, so default settings are in use."
                    .into(),
            ),
        ),
        None => (Settings::default().into(), None),
    }
}

/**
 * Write to a temporary file, keep the last good file as a backup, then swap.
 */
pub fn save(paths: &AppPaths, profiles: &Profiles) -> Result<()> {
    fs::create_dir_all(&paths.app).with_context(|| format!("Cannot create {}", paths.app.display()))?;
    let file = paths.settings();
    let temp = file.with_extension("tmp");
    let mut out = File::create(&temp).with_context(|| {
        format!("Cannot write to {}. Move the app to a folder you can write to", paths.app.display())
    })?;
    out.write_all(&protect::encrypt(&Zeroizing::new(serde_json::to_vec(profiles)?))?)?;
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
        let mut profiles = Profiles::from(Settings::default());
        profiles.current_mut().settings.import.to_user = "ONE".into();
        save(&paths, &profiles).unwrap();
        profiles.current_mut().settings.import.to_user = "TWO".into();
        save(&paths, &profiles).unwrap();
        assert_eq!(load(&paths).0, profiles);
        fs::write(paths.settings(), "{broken").unwrap();
        let (loaded, warning) = load(&paths);
        assert_eq!(loaded.current().settings.import.to_user, "ONE");
        assert!(warning.is_some());
        save(&paths, &loaded).unwrap();
        assert_eq!(parse(&paths.settings().with_extension("bak")).unwrap(), loaded);
    }

    /**
     * A file from version 0.1.0 opens as the first profile, with the passwords that Windows kept for it.
     * A file with broken profiles is not taken for an old one.
     */
    #[test]
    fn a_file_without_profiles_becomes_the_first_one() {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::in_folder(dir.path().to_path_buf());
        let mut settings = Settings::default();
        settings.import.to_user = "HR_TEST".into();
        fs::write(paths.settings(), protect::encrypt(&serde_json::to_vec(&settings).unwrap()).unwrap()).unwrap();
        let (mut profiles, warning) = load(&paths);
        assert!(warning.is_none());
        assert_eq!(profiles.current().settings, settings);
        let forgotten = std::cell::RefCell::new(Vec::new());
        let take = |key: &str| Ok((key != "export").then(|| Secret::new(format!("{key}#1"))));
        for _ in 0..2 {
            let forget = |key: &str| forgotten.borrow_mut().push(key.to_string());
            move_passwords(&paths, ["admin", "import", "export"], take, forget).unwrap();
        }
        assert_eq!(*forgotten.borrow(), ["admin", "import"]);
        let file = fs::read(paths.settings()).unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("import#1"), "the file is not encrypted");
        profiles = load(&paths).0;
        let saved = &profiles.current().passwords;
        assert_eq!((saved.get(1).unwrap().expose(), saved.get(2)), ("import#1", None));
        assert_eq!(profiles.current().settings, settings);
        profiles.add("Second", Settings::default(), Default::default()).unwrap();
        save(&paths, &profiles).unwrap();
        assert_eq!(load(&paths).0, profiles);
        fs::remove_file(paths.settings().with_extension("bak")).unwrap();
        fs::write(paths.settings(), protect::encrypt(br#"{"current":3,"list":[]}"#).unwrap()).unwrap();
        assert!(load(&paths).1.is_some());
    }
}
