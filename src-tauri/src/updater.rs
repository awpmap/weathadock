//! In-app updates from GitHub Releases. The app asks GitHub for the latest release, downloads
//! its installer over HTTPS, checks it against the SHA-256 GitHub publishes for the file, and
//! runs it when the person chooses "Restart to update". On a Mac the download is the app itself,
//! packed; it is unpacked, checked and put in the place of the running copy.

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
    installer: Option<PathBuf>,
}

impl Default for UpdateState {
    fn default() -> Self {
        // Development builds have no installer to replace.
        let status = if cfg!(debug_assertions) || !can_update() { "unsupported" } else { "idle" };
        UpdateState { status, new_version: None, percent: None, error: None, checked_at: None, installer: None }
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

    pub fn is_ready(&self) -> Option<String> {
        let s = self.state.lock().unwrap();
        (s.status == "ready").then(|| s.new_version.clone().unwrap_or_default())
    }

    fn set(&self, app: &AppHandle, change: impl FnOnce(&mut UpdateState)) {
        change(&mut self.state.lock().unwrap());
        let _ = app.emit("sky:updateState", self.public(app));
    }

    /// Check for a newer release and download it. Safe to call at any time.
    pub async fn check(&self, app: &AppHandle) -> Value {
        let status = self.state.lock().unwrap().status;
        if status == "unsupported" || status == "ready" {
            return self.public(app);
        }
        let Ok(_guard) = self.busy.try_lock() else { return self.public(app) };
        self.set(app, |s| {
            s.status = "checking";
            s.error = None;
        });
        if let Err(message) = self.run(app).await {
            self.set(app, |s| {
                s.status = "error";
                s.error = Some(message.chars().take(200).collect());
            });
        }
        self.public(app)
    }

    async fn run(&self, app: &AppHandle) -> Result<(), String> {
        // No installer is waiting to be run at this point, so whatever is in the folder has
        // already been installed or was never used. Each one is several megabytes.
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
            self.set(app, |s| {
                s.status = "up-to-date";
                s.new_version = None;
                s.checked_at = Some(now_iso());
            });
            return Ok(());
        }
        let asset = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"].as_str().map_or(false, |n| n.to_lowercase().ends_with(PACKAGE)));
        // The Mac app is added to a release a few minutes after the Windows one, and a release
        // can be for Windows alone: neither is anything to report.
        if cfg!(target_os = "macos") && asset.is_none() {
            self.set(app, |s| {
                s.status = "up-to-date";
                s.checked_at = Some(now_iso());
            });
            return Ok(());
        }
        let asset = asset.ok_or("The new release has no installer attached yet. Try again in a few minutes.")?;
        let url = asset["browser_download_url"].as_str().ok_or("The release is missing its download link.")?;
        if !url.starts_with("https://github.com/awpmap/weathadock/releases/download/") {
            return Err("The release points at an unexpected download address.".into());
        }
        let expected = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase);
        let total = asset["size"].as_u64().unwrap_or(0);
        self.set(app, |s| {
            s.status = "downloading";
            s.new_version = Some(latest.clone());
            s.percent = Some(0);
        });

        // Installers are large, so this request gets its own generous timeout.
        let mut res = net
            .client()
            .get(url)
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
        match expected {
            Some(e) if e != actual => return Err("The downloaded update did not match its published checksum, so it was discarded.".into()),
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
        let file = dir.join(format!("WeathaDock-{latest}{PACKAGE}"));
        tokio::fs::write(&file, &bytes).await.map_err(|_| unsaved)?;
        #[cfg(target_os = "macos")]
        let file = unpack(&file).ok_or("The downloaded update is damaged, so it was discarded.")?;
        self.set(app, |s| {
            s.status = "ready";
            s.percent = Some(100);
            s.checked_at = Some(now_iso());
            s.installer = Some(file);
        });
        Ok(())
    }

    /// Put the new app in the place of this one, start it and quit.
    #[cfg(target_os = "macos")]
    pub fn install(&self, app: &AppHandle) {
        use crate::macos;
        let fresh = self.state.lock().unwrap().installer.clone();
        let (Some(fresh), Some(home)) = (fresh, macos::bundle()) else { return };
        match macos::replace_app(&home, &fresh).and_then(|_| macos::relaunch(&home)) {
            Ok(_) => app.exit(0),
            Err(e) => self.set(app, |s| {
                s.status = "error";
                crate::trace(format!("update: the app was not replaced: {e}"));
                s.error = Some("macOS didn’t let WeathaDock replace itself. Download the new version from its GitHub page instead.".into());
                s.installer = None;
            }),
        }
    }

    /// Run the downloaded installer (passive mode, relaunch afterwards) and quit.
    #[cfg(not(target_os = "macos"))]
    pub fn install(&self, app: &AppHandle) {
        let installer = self.state.lock().unwrap().installer.clone();
        let Some(path) = installer else { return };
        match std::process::Command::new(&path).args(["/P", "/R"]).spawn() {
            Ok(_) => app.exit(0),
            Err(e) => self.set(app, |s| {
                s.status = "error";
                // the system's own error text means nothing to a person; it goes to the log
                crate::trace(format!("update: installer did not start: {e}"));
                s.error = Some("Couldn’t start the update. Try again from Settings.".into());
                s.installer = None;
            }),
        }
    }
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
        assert!(home.join("Contents/MacOS/weathadock").exists() && !home.join("old").exists());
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
