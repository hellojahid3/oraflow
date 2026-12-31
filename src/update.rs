use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

use crate::{elevate, https, process};

/**
 * The version of this program.
 */
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/**
 * Given to the new version when it starts after an update.
 */
pub const UPDATED: &str = "--updated";

const LATEST: &str = "https://api.github.com/repos/hellojahid3/oraflow/releases/latest";
const DOWNLOADS: &str = "https://github.com/hellojahid3/oraflow/releases/download/";
const PROGRAM: &str = "oraflow.exe";
const LICENSES: &str = "THIRD-PARTY-LICENSES.txt";
const MAX_ANSWER: usize = 4 * 1024 * 1024;
const MAX_DOWNLOAD: usize = 200 * 1024 * 1024;

/**
 * Downloads an address: the address, the most bytes to accept, and a function that follows the progress.
 */
pub type Fetch = Arc<dyn Fn(&str, usize, &mut dyn FnMut(usize) -> bool) -> Result<Vec<u8>> + Send + Sync>;

/**
 * A newer version that can be installed.
 */
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    url: String,
    size: usize,
    sha256: String,
}

/**
 * How far a download is, shared between the window and the thread that downloads.
 */
#[derive(Default)]
pub struct Transfer {
    received: AtomicUsize,
    cancel: AtomicBool,
}

impl Transfer {
    /**
     * Ask the download to stop.
     */
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /**
     * Whether the download was asked to stop.
     */
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /**
     * The part that is downloaded, from 0 to 1.
     */
    pub fn part(&self, release: &Release) -> f32 {
        self.received.load(Ordering::SeqCst) as f32 / release.size.max(1) as f32
    }
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: usize,
    browser_download_url: String,
    digest: Option<String>,
}

/**
 * Finds, downloads and installs new versions. Tests replace the parts that reach outside the app.
 */
#[derive(Clone)]
pub struct Updater {
    pub fetch: Fetch,
    /**
     * The program file that is replaced.
     */
    pub exe: PathBuf,
    /**
     * Starts the new version.
     */
    pub start: fn(&Path) -> Result<()>,
}

impl Default for Updater {
    /**
     * Updates this program from its releases on GitHub.
     */
    fn default() -> Self {
        Self { fetch: Arc::new(https::get), exe: std::env::current_exe().unwrap_or_default(), start }
    }
}

/**
 * Start the new version. It gets the rights of this copy, so Windows does not ask again.
 */
fn start(exe: &Path) -> Result<()> {
    Command::new(exe).args([elevate::STARTED, UPDATED]).spawn().context("Cannot start the new version")?;
    Ok(())
}

/**
 * `v1.2.3` or `1.2.3` as numbers. Anything else is not a version of this app.
 */
fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> =
        version.strip_prefix('v').unwrap_or(version).split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/**
 * The SHA-256 of `data` in lower case hex.
 *
 * The `unsafe` call is sound because both buffers have the given lengths and outlive it.
 */
pub fn sha256(data: &[u8]) -> Result<String> {
    let mut hash = [0u8; 32];
    let length = u32::try_from(data.len())?;
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), length, hash.as_mut_ptr(), 32)
    };
    ensure!(status == 0, "The checksum could not be made.");
    Ok(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

/**
 * The tar program of Windows, which also unpacks zip files. Its full path keeps other programs of that name out.
 *
 * The `unsafe` call is sound because the buffer has the given length and outlives it.
 */
fn tar() -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length.min(buffer.len())])).join("tar.exe")
}

impl Updater {
    /**
     * The latest release when it is newer than `current`.
     */
    pub fn check(&self, current: &str) -> Result<Option<Release>> {
        let answer = (self.fetch)(LATEST, MAX_ANSWER, &mut |_| true)?;
        let answer: Answer = serde_json::from_slice(&answer).context("The answer of GitHub could not be read")?;
        let latest = numbers(&answer.tag_name).context("The latest release has no usable version")?;
        if Some(latest) <= numbers(current) {
            return Ok(None);
        }
        let version = latest.map(|number| number.to_string()).join(".");
        let name = format!("oraflow-v{version}-windows-x64.zip");
        let asset = answer.assets.into_iter().find(|asset| asset.name == name);
        let asset = asset.with_context(|| format!("Version {version} has no file for this computer"))?;
        let sha256 = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:")).unwrap_or_default();
        ensure!(sha256.len() == 64, "Version {version} has no checksum, so it cannot be installed.");
        ensure!(asset.browser_download_url.starts_with(DOWNLOADS), "Version {version} is not on the official page.");
        ensure!(asset.size <= MAX_DOWNLOAD, "The file of version {version} is too large.");
        Ok(Some(Release {
            notes: answer.body.unwrap_or_default().chars().take(6000).collect(),
            url: asset.browser_download_url,
            size: asset.size,
            sha256: sha256.to_ascii_lowercase(),
            version,
        }))
    }

    /**
     * The folder beside the program that holds the new files until they are installed.
     */
    fn staging(&self) -> PathBuf {
        self.exe.with_file_name("oraflow-update")
    }

    /**
     * Download and unpack a release. Nothing is written before its checksum is right.
     * Returns the folder with the new files. The program itself is not touched yet.
     */
    pub fn download(&self, release: &Release, transfer: &Transfer) -> Result<PathBuf> {
        let staging = self.staging();
        if staging.exists() {
            fs::remove_dir_all(&staging).with_context(|| format!("Cannot remove {}", staging.display()))?;
        }
        fs::create_dir(&staging)
            .with_context(|| format!("Cannot write beside {}. Check the rights of the folder", self.exe.display()))?;
        let result = self.unpack(release, transfer, &staging);
        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
        }
        result
    }

    /**
     * Fill the folder `staging` with the files of a release.
     */
    fn unpack(&self, release: &Release, transfer: &Transfer, staging: &Path) -> Result<PathBuf> {
        let data = (self.fetch)(&release.url, release.size, &mut |received| {
            transfer.received.store(received, Ordering::SeqCst);
            !transfer.cancelled()
        })?;
        ensure!(
            data.len() == release.size && sha256(&data)? == release.sha256,
            "The download is damaged or was changed on the way, so it was not installed."
        );
        let zip = "update.zip";
        fs::write(staging.join(zip), data).context("Cannot save the download")?;
        let outcome = process::run(
            Command::new(tar()).args(["-xf", zip]).current_dir(staging),
            None,
            Some(Duration::from_secs(60)),
            &transfer.cancel,
            &mut |_| {},
        )?;
        ensure!(!outcome.cancelled, "Cancelled.");
        let files = staging.join(format!("oraflow-v{}-windows-x64", release.version));
        ensure!(
            outcome.code == Some(0) && fs::read(files.join(PROGRAM)).is_ok_and(|data| data.starts_with(b"MZ")),
            "The download could not be unpacked."
        );
        Ok(files)
    }

    /**
     * Put the new program in place and start it. The caller quits after that.
     * A running program cannot be overwritten but can be renamed, so it stays as `.old` until the new one has started.
     * When anything fails, the old program gets its name back.
     */
    pub fn install(&self, files: &Path) -> Result<()> {
        let old = self.exe.with_extension("old");
        fs::rename(&self.exe, &old).context("Cannot replace the program. Close other OraFlow windows and try again")?;
        let result = fs::rename(files.join(PROGRAM), &self.exe)
            .context("Cannot put the new version in place")
            .and_then(|()| (self.start)(&self.exe));
        if let Err(error) = result {
            fs::rename(&old, &self.exe).with_context(|| {
                format!("{error:#}. The old version is still there: rename {} to {PROGRAM}", old.display())
            })?;
            return Err(error);
        }
        if self.exe.with_file_name(LICENSES).is_file() {
            for name in [LICENSES, "LICENSE", "README.md"] {
                let _ = fs::rename(files.join(name), self.exe.with_file_name(name));
            }
        }
        let _ = fs::remove_dir_all(self.staging());
        Ok(())
    }

    /**
     * Delete the program that an update replaced. It may need some seconds to end.
     */
    pub fn remove_old(&self) {
        let old = self.exe.with_extension("old");
        for _ in 0..20 {
            if !old.exists() || fs::remove_file(&old).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * An updater that answers every address with `data`.
     */
    fn updater(exe: PathBuf, data: Vec<u8>) -> Updater {
        Updater { fetch: Arc::new(move |_, _, _| Ok(data.clone())), exe, start: |_| Ok(()) }
    }

    /**
     * What GitHub says about a release with this tag, checksum and address.
     */
    fn answer(tag: &str, digest: &str, address: &str) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","body":null,"assets":[{{"name":"oraflow-{tag}-windows-x64.zip","size":5,
            "browser_download_url":"{address}x.zip","digest":"{digest}"}}]}}"#
        )
        .into_bytes()
    }

    /**
     * Only a newer release with a checksum from the official address is offered.
     */
    #[test]
    fn only_a_newer_official_release_is_offered() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let check = |tag: &str, digest: &str, address: &str| {
            updater(PathBuf::new(), answer(tag, digest, address)).check("0.9.1")
        };
        assert_eq!(check("v0.10.0", &digest, DOWNLOADS).unwrap().unwrap().version, "0.10.0");
        for tag in ["v0.9.1", "v0.9.0", "v0.1.20"] {
            assert_eq!(check(tag, &digest, DOWNLOADS).unwrap(), None, "{tag}");
        }
        assert!(check("nightly", &digest, DOWNLOADS).is_err());
        assert!(check("v1.0.0", "", DOWNLOADS).is_err());
        assert!(check("v1.0.0", &digest, "https://example.com/").is_err());
    }

    /**
     * A good download replaces the program, and the old one is deleted later.
     * A changed download and a version that does not start leave the old program as it was.
     */
    #[test]
    fn the_program_changes_only_after_a_good_download() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("my oraflow.exe");
        fs::write(&exe, "old").unwrap();
        let name = "oraflow-v2.0.0-windows-x64";
        let source = dir.path().join("source");
        fs::create_dir_all(source.join(name)).unwrap();
        fs::write(source.join(name).join(PROGRAM), "MZ new").unwrap();
        let made = Command::new(tar()).args(["-a", "-cf", "a.zip", name]).current_dir(&source).status().unwrap();
        assert!(made.success());
        let zip = fs::read(source.join("a.zip")).unwrap();
        let release = Release {
            version: "2.0.0".into(),
            notes: String::new(),
            url: DOWNLOADS.into(),
            size: zip.len(),
            sha256: sha256(&zip).unwrap(),
        };

        let mut changed = zip.clone();
        changed[40] ^= 1;
        let bad = updater(exe.clone(), changed);
        assert!(bad.download(&release, &Transfer::default()).is_err());
        assert!(!bad.staging().exists());

        let mut good = updater(exe.clone(), zip);
        good.start = |_| anyhow::bail!("blocked");
        let files = good.download(&release, &Transfer::default()).unwrap();
        assert!(good.install(&files).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        good.start = |_| Ok(());
        let files = good.download(&release, &Transfer::default()).unwrap();
        good.install(&files).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "MZ new");
        assert!(!good.staging().exists());
        good.remove_old();
        assert!(!exe.with_extension("old").exists());
    }

    /**
     * The checksum matches the published test value of SHA-256.
     */
    #[test]
    fn checksum_is_sha256() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
