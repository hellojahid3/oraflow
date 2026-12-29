use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::model::Settings;
use crate::secret::Secret;

/**
 * The longest profile name, in characters.
 */
const LONGEST_NAME: usize = 40;

/**
 * The logon passwords of a profile. An empty one is not saved yet.
 */
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPasswords {
    pub admin: Secret,
    pub import: Secret,
    pub export: Secret,
}

impl SavedPasswords {
    /**
     * The password of the admin, import or export account, counted from 0.
     */
    pub fn slot(&mut self, account: usize) -> &mut Secret {
        match account {
            0 => &mut self.admin,
            1 => &mut self.import,
            _ => &mut self.export,
        }
    }

    /**
     * The saved password of an account, or `None` when there is none.
     */
    pub fn get(&self, account: usize) -> Option<Secret> {
        let password = [&self.admin, &self.import, &self.export][account];
        (!password.expose().is_empty()).then(|| password.clone())
    }
}

/**
 * Everything that is saved for one database or project.
 */
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub settings: Settings,
    #[serde(default)]
    pub passwords: SavedPasswords,
}

/**
 * All profiles and the one in use. There is always at least one.
 */
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profiles {
    current: usize,
    list: Vec<Profile>,
}

impl From<Settings> for Profiles {
    /**
     * One profile with these settings.
     */
    fn from(settings: Settings) -> Self {
        Self { current: 0, list: vec![Profile { name: "Default".into(), settings, passwords: Default::default() }] }
    }
}

impl Profiles {
    /**
     * Whether the data read from a file can be used.
     */
    pub fn is_valid(&self) -> bool {
        self.current < self.list.len()
    }

    /**
     * Every profile, in the order they were made.
     */
    pub fn list(&self) -> &[Profile] {
        &self.list
    }

    /**
     * The position of the profile in use.
     */
    pub fn position(&self) -> usize {
        self.current
    }

    /**
     * The profile in use.
     */
    pub fn current(&self) -> &Profile {
        &self.list[self.current]
    }

    /**
     * The profile in use, to change it.
     */
    pub fn current_mut(&mut self) -> &mut Profile {
        &mut self.list[self.current]
    }

    /**
     * Use another profile.
     */
    pub fn select(&mut self, index: usize) {
        self.current = index.min(self.list.len() - 1);
    }

    /**
     * Add a profile and use it.
     */
    pub fn add(&mut self, name: &str, settings: Settings, passwords: SavedPasswords) -> Result<()> {
        let name = self.free_name(name, None)?;
        self.list.push(Profile { name, settings, passwords });
        self.current = self.list.len() - 1;
        Ok(())
    }

    /**
     * Give a profile another name.
     */
    pub fn rename(&mut self, index: usize, name: &str) -> Result<()> {
        let name = self.free_name(name, Some(index))?;
        self.list[index].name = name;
        Ok(())
    }

    /**
     * Empty a profile. Its name and the paths of its Oracle tools stay.
     */
    pub fn reset(&mut self, index: usize) {
        let profile = &mut self.list[index];
        let tools = std::mem::take(&mut profile.settings.tools);
        profile.settings = Settings { tools, ..Default::default() };
        profile.passwords = SavedPasswords::default();
    }

    /**
     * Take out a profile. When it is in use, the one before it is used next. The last profile stays.
     */
    pub fn remove(&mut self, index: usize) -> Result<Profile> {
        ensure!(self.list.len() > 1, "The last profile cannot be deleted.");
        let removed = self.list.remove(index);
        if index <= self.current {
            self.current = self.current.saturating_sub(1);
        }
        Ok(removed)
    }

    /**
     * The trimmed name, if no profile other than `except` has it.
     */
    fn free_name(&self, name: &str, except: Option<usize>) -> Result<String> {
        let name = name.trim();
        ensure!(!name.is_empty(), "Enter a profile name.");
        ensure!(name.chars().count() <= LONGEST_NAME, "Use at most {LONGEST_NAME} characters for the name.");
        let taken = self
            .list
            .iter()
            .enumerate()
            .any(|(index, profile)| Some(index) != except && profile.name.to_lowercase() == name.to_lowercase());
        ensure!(!taken, "There is already a profile named {name}.");
        Ok(name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Names stay unique, passwords stay apart and out of debug text, and one profile always remains.
     */
    #[test]
    fn profiles_are_added_renamed_and_removed() {
        let mut profiles = Profiles::from(Settings::default());
        assert!(profiles.remove(0).is_err());
        for bad in ["", "  ", "DEFAULT", &"x".repeat(41)] {
            assert!(profiles.add(bad, Settings::default(), Default::default()).is_err(), "{bad}");
        }
        let passwords = SavedPasswords { admin: Secret::new("Live#1"), ..Default::default() };
        profiles.add(" ERP live ", Settings::default(), passwords).unwrap();
        profiles.add("ERP test", Settings::default(), Default::default()).unwrap();
        assert!(profiles.current().passwords.get(0).is_none());
        assert!(!format!("{profiles:?}").contains("Live#1"));
        assert!(profiles.rename(2, "erp LIVE").is_err());
        profiles.rename(2, "ERP TEST").unwrap();
        assert_eq!(profiles.remove(2).unwrap().name, "ERP TEST");
        assert_eq!((profiles.position(), profiles.current().name.as_str()), (1, "ERP live"));
        assert_eq!(profiles.current().passwords.get(0).unwrap().expose(), "Live#1");
        profiles.remove(0).unwrap();
        assert_eq!(profiles.current().name, "ERP live");
        assert!(profiles.is_valid());
    }
}
