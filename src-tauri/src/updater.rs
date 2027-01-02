//! In-app updates from GitHub Releases. The app asks GitHub for the latest release and says when
//! there is a newer one. Nothing is downloaded until the person chooses "Update now": then it fetches
//! the installer over HTTPS, checks it against the SHA-256 GitHub publishes for the file, and runs
//! it. On a Mac the download is the app itself, packed; it is unpacked, checked and put in the place
//! of the running copy.

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

const LATEST: &str = "https://api.github.com/repos/awpmap/weathadock/releases/latest";

/// The file of a release that updates this system's app.
const PACKAGE: &str = if cfg!(target_os = "macos") { "_aarch64.app.tar.gz" } else { "-setup.exe" };

#[derive(Default)]
pub struct Updater {
    state: Mutex<UpdateState>,
    busy: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct UpdateState {
    status: &'static str,
    new_version: Option<String>,
    percent: Option<u32>,
    error: Option<String>,
    checked_at: Option<String>,
    found: Option<Package>,
}

/// The file of a newer release, as GitHub describes it.
#[derive(Clone)]
struct Package {
    version: String,
    url: String,
    sha256: Option<String>,
    size: u64,
}

impl Default for UpdateState {
    fn default() -> Self {
        // Development builds have no installer to replace.
        let status = if cfg!(debug_assertions) || !can_update() { "unsupported" } else { "idle" };
        UpdateState { status, new_version: None, percent: None, error: None, checked_at: None, found: None }
    }
}

#[cfg(target_os = "macos")]
fn can_update() -> bool {
    crate::macos::is_installed()
}
#[cfg(not(target_os = "macos"))]
fn can_update() -> bool {
    cfg!(windows)
}

fn version_parts(v: &str) -> Vec<u64> {
    v.trim_start_matches('v').split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok()).collect()
}

fn now_iso() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Deletes the installers kept from earlier updates, and nothing else. One that is still
/// running cannot be deleted and is left for the next check.
async fn clear_old_installers(dir: &std::path::Path) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else { return };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("weathadock-") && name.ends_with(PACKAGE) {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
}

impl Updater {
    pub fn public(&self, app: &AppHandle) -> Value {
        let s = self.state.lock().unwrap().clone();
        json!({
            "version": app.package_info().version.to_string(), "status": s.status, "newVersion": s.new_version,
            "percent": s.percent, "error": s.error, "checkedAt": s.checked_at,
        })
    }

    /// The newer version that waits for the person's word.
    pub fn available(&self) -> Option<String> {
        let s = self.state.lock().unwrap();
        (s.status == "available").then(|| s.new_version.clone().unwrap_or_default())
    }

    fn set(&self, app: &AppHandle, change: impl FnOnce(&mut UpdateState)) {
        change(&mut self.state.lock().unwrap());
        let _ = app.emit("sky:updateState", self.public(app));
    }

    fn fail(&self, app: &AppHandle, message: String) {
        self.set(app, |s| {
            s.status = "error";
            s.error = Some(message.chars().take(200).collect());
            s.found = None;
        });
    }

    /// See whether there is a newer release, and no more. Safe to call at any time.
    pub async fn check(&self, app: &AppHandle) -> Value {
        let status = self.state.lock().unwrap().status;
        if status == "unsupported" {
            return self.public(app);
        }
        let Ok(_guard) = self.busy.try_lock() else { return self.public(app) };
        self.set(app, |s| {
            s.status = "checking";
            s.error = None;
        });
        match self.look(app).await {
            // One found earlier still waits: a check without an answer does not take it back.
            Err(_) if self.state.lock().unwrap().found.is_some() => self.set(app, |s| s.status = "available"),
            Err(message) => self.fail(app, message),
            Ok(found) => self.set(app, |s| {
                s.status = if found.is_some() { "available" } else { "up-to-date" };
                s.new_version = found.as_ref().map(|p| p.version.clone());
                s.percent = None;
                s.checked_at = Some(now_iso());
                s.found = found;
            }),
        }
        self.public(app)
    }

    /// Download the release found by the last check, install it and restart. The person asked for it.
    pub async fn update(&self, app: &AppHandle) {
        let Ok(_guard) = self.busy.try_lock() else { return };
        let Some(package) = self.state.lock().unwrap().found.clone() else { return };
        self.set(app, |s| {
            s.status = "downloading";
            s.error = None;
            s.percent = Some(0);
        });
        let done = match self.download(app, &package).await {
            Ok(file) => install(app, &file),
            Err(message) => Err(message),
        };
        if let Err(message) = done {
            self.fail(app, message);
        }
    }

    /// The package of the latest release, when that is newer than this app.
    async fn look(&self, app: &AppHandle) -> Result<Option<Package>, String> {
        // Whatever is in the folder has already been installed or was never used. Each one is
        // several megabytes.
        if let Ok(cache) = app.path().app_cache_dir() {
            clear_old_installers(&cache.join("updates")).await;
        }
        let net = app.state::<crate::net::Net>();
        let release: Value = net
            .client()
            .get(LATEST)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|_| "Couldn’t reach GitHub to check for updates.")?
            .error_for_status()
            .map_err(|_| "GitHub did not answer the update check. Try again later.")?
            .json()
            .await
            .map_err(|_| "GitHub’s answer to the update check couldn’t be read.")?;
        let latest = release["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
        let current = app.package_info().version.to_string();
        if latest.is_empty() || version_parts(&latest) <= version_parts(&current) {
            return Ok(None);
        }
        let asset = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"].as_str().map_or(false, |n| n.to_lowercase().ends_with(PACKAGE)));
        // The Mac app is added to a release a few minutes after the Windows one, and a release
        // can be for Windows alone: neither is anything to report.
        if cfg!(target_os = "macos") && asset.is_none() {
            return Ok(None);
        }
        let asset = asset.ok_or("The new release has no installer attached yet. Try again in a few minutes.")?;
        let url = asset["browser_download_url"].as_str().ok_or("The release is missing its download link.")?;
        if !url.starts_with("https://github.com/awpmap/weathadock/releases/download/") {
            return Err("The release points at an unexpected download address.".into());
        }
        Ok(Some(Package {
            version: latest,
            url: url.into(),
            sha256: asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
            size: asset["size"].as_u64().unwrap_or(0),
        }))
    }

    /// Fetch and check a package. The answer is what to install.
    async fn download(&self, app: &AppHandle, package: &Package) -> Result<PathBuf, String> {
        let net = app.state::<crate::net::Net>();
        let total = package.size;
        // Installers are large, so this request gets its own generous timeout.
        let mut res = net
            .client()
            .get(&package.url)
            .timeout(std::time::Duration::from_secs(600))
            .send()
            .await
            .map_err(|_| "The update couldn’t be downloaded. Try again later.")?
            .error_for_status()
            .map_err(|_| "The update couldn’t be downloaded. Try again later.")?;
        let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
        let mut hasher = Sha256::new();
        let mut shown = 0;
        while let Some(chunk) = res.chunk().await.map_err(|_| "The download was interrupted. Try again later.")? {
            hasher.update(&chunk);
            bytes.extend_from_slice(&chunk);
            if total > 0 {
                let percent = (bytes.len() as u64 * 100 / total).min(100) as u32;
                if percent >= shown + 2 {
                    shown = percent;
                    self.set(app, |s| s.percent = Some(percent));
                }
            }
        }
        let actual = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>();
        match &package.sha256 {
            Some(e) if *e != actual => return Err("The downloaded update did not match its published checksum, so it was discarded.".into()),
            Some(_) => {}
            None => {
                if total > 0 && bytes.len() as u64 != total {
                    return Err("The downloaded update was incomplete.".into());
                }
            }
        }
        // Messages shown in Settings are plain sentences: no library text and no web addresses.
        let unsaved = "The update couldn’t be saved to disk.";
        let dir = app.path().app_cache_dir().map_err(|_| unsaved)?.join("updates");
        tokio::fs::create_dir_all(&dir).await.map_err(|_| unsaved)?;
        let file = dir.join(format!("WeathaDock-{}{PACKAGE}", package.version));
        tokio::fs::write(&file, &bytes).await.map_err(|_| unsaved)?;
        #[cfg(target_os = "macos")]
        let file = unpack(&file).ok_or("The downloaded update is damaged, so it was discarded.")?;
        Ok(file)
    }
}

/// Put the new app in the place of this one, start it and quit.
#[cfg(target_os = "macos")]
fn install(app: &AppHandle, fresh: &std::path::Path) -> Result<(), String> {
    use crate::macos;
    let home = macos::bundle().ok_or("WeathaDock could not find itself on this Mac.")?;
    macos::replace_app(&home, fresh).and_then(|_| macos::relaunch(&home)).map_err(|e| {
        crate::trace(format!("update: the app was not replaced: {e}"));
        "macOS didn’t let WeathaDock replace itself. Download the new version from its GitHub page instead.".to_string()
    })?;
    app.exit(0);
    Ok(())
}

/// Run the downloaded installer (passive mode, relaunch afterwards) and quit.
#[cfg(not(target_os = "macos"))]
fn install(app: &AppHandle, installer: &std::path::Path) -> Result<(), String> {
    std::process::Command::new(installer).args(["/P", "/R"]).spawn().map_err(|e| {
        // the system's own error text means nothing to a person; it goes to the log
        crate::trace(format!("update: installer did not start: {e}"));
        "Couldn’t start the update. Try again from Settings.".to_string()
    })?;
    app.exit(0);
    Ok(())
}

/// Unpack a downloaded app beside its archive and check that its seal is whole.
#[cfg(target_os = "macos")]
fn unpack(archive: &std::path::Path) -> Option<PathBuf> {
    use std::process::Command;
    let dir = archive.with_file_name("new");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let unpacked = Command::new("/usr/bin/tar").arg("-xzf").arg(archive).arg("-C").arg(&dir).status().ok()?.success();
    let _ = std::fs::remove_file(archive);
    let app = dir.join("WeathaDock.app");
    let whole = unpacked && Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&app).status().ok()?.success();
    whole.then_some(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run by the Mac build with the real package: it unpacks, its seal is checked, and it takes
    /// the place of an older copy.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_update_takes_the_place_of_the_app() {
        let Ok(archive) = std::env::var("WEATHADOCK_TEST_ARCHIVE") else { return };
        let dir = std::env::temp_dir().join("weathadock-update-test");
        let _ = std::fs::remove_dir_all(&dir);
        let home = dir.join("WeathaDock.app");
        std::fs::create_dir_all(home.join("old")).unwrap();
        std::fs::copy(archive, dir.join("a.tar.gz")).unwrap();
        let fresh = unpack(&dir.join("a.tar.gz")).expect("a whole app");
        crate::macos::replace_app(&home, &fresh).unwrap();
        assert!(home.join("Contents/MacOS/WeathaDock").exists() && !home.join("old").exists());
        std::fs::write(dir.join("bad.tar.gz"), "not an archive").unwrap();
        assert!(unpack(&dir.join("bad.tar.gz")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(version_parts("v1.10.0") > version_parts("1.9.3"));
        assert!(version_parts("1.1.0") <= version_parts("1.1.0"));
        assert!(version_parts("1.0.1") < version_parts("1.1.0"));
    }
}
