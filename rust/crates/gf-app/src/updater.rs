//! Application update service porting `src/GlassFolders.App/Services/UpdateService.cs`.
//!
//! - Schedules a first background check 1 minute after startup, then every 24 hours
//!   when `settings.check_for_updates` is enabled.
//! - Manual checks ("Check for updates" in Settings → About) always show a result.
//! - **Dev-identity safety guard (`!gf_core::identity::IS_FINAL`)**: in dev builds,
//!   the updater ONLY checks and reports — it NEVER downloads or runs any installer,
//!   because published GitHub releases contain the C# installer.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use gf_core::identity;
use gf_core::launch::{LaunchRequest, Launcher};
use gf_core::log::DiagnosticService;
use gf_core::updates::{ReleaseInfo, Version};
use gf_ui::appearance::AppearanceService;
use gf_ui::dialogs::{
    GlassMessageBox, GlassMessageBoxOptions, GlassMessageButtons, GlassMessageKind,
    GlassMessageResult,
};
use gf_win::http;
use gf_win::message_window::post_message;
use gf_win::shell::launch::ShellLauncher;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

/// Timer ID for periodic background update checks (`1 min` first, then `24 h`).
pub const UPDATE_TIMER_ID: usize = 0x4746_0302;
pub const UPDATE_FIRST_CHECK_MS: u32 = 60_000;
pub const UPDATE_INTERVAL_MS: u32 = 24 * 60 * 60 * 1_000;

const USER_AGENT: &str = "GlassFolders";
const ACCEPT_GITHUB_JSON: &str = "application/vnd.github+json";
const MAX_METADATA_BYTES: usize = 2 * 1024 * 1024;
#[allow(dead_code)] // Used when `final-identity` feature is enabled.
const INSTALLER_ARGS: &str = "/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=1";

/// Transport abstraction so unit tests exercise update checks and checksum
/// verification offline without touching GitHub or running installers.
pub trait UpdateClient: Send + Sync {
    fn fetch_latest(&self) -> Result<Option<ReleaseInfo>, String>;
    #[allow(dead_code)] // Used by `download_and_verify` in tests and final-identity builds.
    fn fetch_checksums(&self, url: &str) -> Result<String, String>;
    #[allow(dead_code)] // Used by `download_and_verify` in tests and final-identity builds.
    fn download_installer(&self, url: &str, dest: &Path, max_bytes: u64) -> Result<(), String>;
}

/// Real WinHTTP client querying `ReleaseInfo::LATEST_RELEASE_API`.
#[derive(Default)]
pub struct WinHttpUpdateClient;

impl UpdateClient for WinHttpUpdateClient {
    fn fetch_latest(&self) -> Result<Option<ReleaseInfo>, String> {
        let resp = http::get_bytes(
            ReleaseInfo::LATEST_RELEASE_API,
            USER_AGENT,
            Some(ACCEPT_GITHUB_JSON),
            MAX_METADATA_BYTES,
        )?;
        if resp.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(format!("GitHub returned HTTP {}", resp.status));
        }
        let body = String::from_utf8_lossy(&resp.body);
        Ok(ReleaseInfo::parse(&body))
    }

    fn fetch_checksums(&self, url: &str) -> Result<String, String> {
        let resp = http::get_bytes(url, USER_AGENT, None, MAX_METADATA_BYTES)?;
        if !(200..300).contains(&resp.status) {
            return Err(format!("Checksums returned HTTP {}", resp.status));
        }
        Ok(String::from_utf8_lossy(&resp.body).into_owned())
    }

    fn download_installer(&self, url: &str, dest: &Path, max_bytes: u64) -> Result<(), String> {
        let _ = http::download_to_file(url, dest, USER_AGENT, max_bytes)?;
        Ok(())
    }
}

/// Pure outcome of comparing a fetched release against the current app version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate {
        current: String,
    },
    Unreadable,
    Available {
        release: ReleaseInfo,
        current: String,
    },
    Error(String),
}

/// Returns the app's parsed semantic version (3 components).
pub fn current_version() -> Version {
    Version::try_parse(env!("CARGO_PKG_VERSION"))
        .unwrap_or_else(|| Version::try_parse("0.1.0").expect("0.1.0 parses"))
}

/// Formats `v` as `major.minor.build` (matching C# `Version.ToString(3)`).
pub fn format_version_3(v: Version) -> String {
    format!("{}.{}.{}", v.major(), v.minor(), v.build().max(0))
}

/// Whether this copy is allowed to download and run an in-place installer.
///
/// Always `false` in dev identity (`!identity::IS_FINAL`) so dev builds never
/// download or run the C# release installer.
pub fn can_install_in_place(is_final: bool, is_portable: bool, base_dir: &Path) -> bool {
    is_final && !is_portable && base_dir.join("unins000.exe").is_file()
}

/// Evaluates a raw fetch result against `current`.
pub fn evaluate_check(
    current: Version,
    fetched: Result<Option<ReleaseInfo>, String>,
) -> UpdateOutcome {
    let current_text = format_version_3(current);
    match fetched {
        Err(err) => UpdateOutcome::Error(err),
        Ok(None) => UpdateOutcome::Unreadable,
        Ok(Some(release)) => {
            if release.is_newer_than(&current) {
                UpdateOutcome::Available {
                    release,
                    current: current_text,
                }
            } else {
                UpdateOutcome::UpToDate {
                    current: current_text,
                }
            }
        }
    }
}

/// Downloads the installer and `SHA256SUMS.txt` into `updates_dir`, enforces
/// `release.installer_size`, and verifies SHA-256. Refuses immediately when
/// `allow_download` is `false` (dev identity).
#[allow(dead_code)] // Called by tests and final-identity builds.
pub fn download_and_verify(
    client: &dyn UpdateClient,
    release: &ReleaseInfo,
    updates_dir: &Path,
    allow_download: bool,
) -> Result<PathBuf, String> {
    if !allow_download {
        return Err(
            "Dev build updater only checks and reports; downloads are disabled.".to_owned(),
        );
    }
    if updates_dir.exists() {
        let _ = std::fs::remove_dir_all(updates_dir);
    }
    std::fs::create_dir_all(updates_dir)
        .map_err(|e| format!("Could not create Updates directory: {e}"))?;

    let checksums = client.fetch_checksums(&release.checksums)?;
    let dest = updates_dir.join(release.installer_name());
    let max_bytes = u64::try_from(release.installer_size).unwrap_or(0);
    client.download_installer(&release.installer, &dest, max_bytes)?;

    let mut file =
        File::open(&dest).map_err(|e| format!("Could not open downloaded installer: {e}"))?;
    let matches = release
        .matches(&checksums, &mut file)
        .map_err(|e| format!("Could not verify checksum: {e}"))?;
    drop(file);
    if !matches {
        let _ = std::fs::remove_file(&dest);
        return Err(
            "The download does not match the release's checksum, so it was not run.".to_owned(),
        );
    }
    Ok(dest)
}

/// Pending background check result delivered to the UI thread.
pub struct PendingUpdateCheck {
    pub asked_for: bool,
    pub outcome: UpdateOutcome,
}

/// Coordinates periodic and manual update checks on a worker thread.
pub struct UpdateController {
    busy: bool,
    offered: Option<Version>,
    pending: Arc<Mutex<Option<PendingUpdateCheck>>>,
    /// Where the verified installer is, or why there is none.
    downloaded: Arc<Mutex<Option<Result<PathBuf, String>>>>,
}

impl UpdateController {
    pub fn new() -> Self {
        Self {
            busy: false,
            offered: None,
            pending: Arc::new(Mutex::new(None)),
            downloaded: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts an asynchronous update check on a background thread if one is
    /// not already running, posting `notify_msg` to `notify_hwnd` when ready.
    pub fn start_check(&mut self, asked_for: bool, notify_hwnd: HWND, notify_msg: u32) {
        if self.busy {
            return;
        }
        self.busy = true;
        let pending = Arc::clone(&self.pending);
        let hwnd_raw = notify_hwnd.0 as usize;
        let current = current_version();
        let _ = thread::Builder::new()
            .name("gf-update-check".to_owned())
            .spawn(move || {
                let client = WinHttpUpdateClient;
                let outcome = evaluate_check(current, client.fetch_latest());
                if let Ok(mut slot) = pending.lock() {
                    *slot = Some(PendingUpdateCheck { asked_for, outcome });
                }
                let target = HWND(hwnd_raw as *mut core::ffi::c_void);
                let _ = post_message(target, notify_msg, WPARAM(0), LPARAM(0));
            });
    }

    /// Downloads and verifies the installer of `release` on a background
    /// thread, so the app keeps working meanwhile, and posts `notify` when done.
    fn start_download(
        &mut self,
        client: impl UpdateClient + 'static,
        release: ReleaseInfo,
        updates_dir: PathBuf,
        allow_download: bool,
        notify: (HWND, u32),
    ) {
        self.busy = true;
        let downloaded = Arc::clone(&self.downloaded);
        let (hwnd_raw, notify_msg) = (notify.0.0 as usize, notify.1);
        let started = thread::Builder::new()
            .name("gf-update-download".to_owned())
            .spawn(move || {
                let result = download_and_verify(&client, &release, &updates_dir, allow_download);
                if let Ok(mut slot) = downloaded.lock() {
                    *slot = Some(result);
                }
                let target = HWND(hwnd_raw as *mut core::ffi::c_void);
                let _ = post_message(target, notify_msg, WPARAM(0), LPARAM(0));
            });
        if started.is_err() {
            self.busy = false;
        }
    }

    /// Runs the downloaded installer, or says why it could not be used.
    fn finish_download(
        result: Result<PathBuf, String>,
        owner: Option<HWND>,
        appearance: &AppearanceService,
        log: &DiagnosticService,
    ) {
        match result {
            Ok(installer_path) => {
                let req = LaunchRequest {
                    file_name: installer_path.to_string_lossy().into_owned(),
                    arguments: Some(INSTALLER_ARGS.to_owned()),
                    working_directory: None,
                };
                let _ = ShellLauncher.launch(&req);
            }
            Err(err) => {
                log.log_warn(&format!("Update download failed: {err}"), None);
                let msg = format!("The update could not be completed.\n\n{err}");
                GlassMessageBox::show(
                    owner,
                    appearance,
                    &GlassMessageBoxOptions::new("Update failed", &msg)
                        .with_kind(GlassMessageKind::Error),
                );
            }
        }
    }

    /// Consumes a completed check or download and presents the appropriate
    /// dialog on the UI thread. `notify` is posted when a download started
    /// here is done.
    pub fn handle_result(
        &mut self,
        owner: Option<HWND>,
        appearance: &AppearanceService,
        is_portable: bool,
        updates_dir: &Path,
        notify: (HWND, u32),
        log: &DiagnosticService,
    ) {
        self.busy = false;
        if let Some(result) = self.downloaded.lock().ok().and_then(|mut g| g.take()) {
            Self::finish_download(result, owner, appearance, log);
            return;
        }
        let Some(check) = self.pending.lock().ok().and_then(|mut g| g.take()) else {
            return;
        };
        let asked_for = check.asked_for;
        match check.outcome {
            UpdateOutcome::UpToDate { current } => {
                if asked_for {
                    let msg = format!("Version {current} is the latest.");
                    GlassMessageBox::show(
                        owner,
                        appearance,
                        &GlassMessageBoxOptions::new("You're up to date", &msg)
                            .with_kind(GlassMessageKind::Success),
                    );
                }
            }
            UpdateOutcome::Unreadable => {
                if asked_for {
                    GlassMessageBox::show(
                        owner,
                        appearance,
                        &GlassMessageBoxOptions::new(
                            "Updates could not be read",
                            "GitHub did not give a release that can be installed. Try again later.",
                        )
                        .with_kind(GlassMessageKind::Warning),
                    );
                }
            }
            UpdateOutcome::Error(err) => {
                log.log_warn(&format!("Update check failed: {err}"), None);
                if asked_for {
                    let msg = format!("The update could not be completed.\n\n{err}");
                    GlassMessageBox::show(
                        owner,
                        appearance,
                        &GlassMessageBoxOptions::new("Update failed", &msg)
                            .with_kind(GlassMessageKind::Error),
                    );
                }
            }
            UpdateOutcome::Available { release, current } => {
                if !self.should_present_offer(asked_for, release.version) {
                    return;
                }
                self.present_offer(
                    owner,
                    appearance,
                    &release,
                    &current,
                    is_portable,
                    updates_dir,
                    notify,
                    log,
                );
            }
        }
    }

    fn should_present_offer(&mut self, asked_for: bool, version: Version) -> bool {
        if !asked_for && self.offered == Some(version) {
            return false;
        }
        self.offered = Some(version);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn present_offer(
        &mut self,
        owner: Option<HWND>,
        appearance: &AppearanceService,
        release: &ReleaseInfo,
        current: &str,
        is_portable: bool,
        updates_dir: &Path,
        notify: (HWND, u32),
        log: &DiagnosticService,
    ) {
        let title = format!("GlassFolders {} is available", release.version_text());

        // Strict dev-identity safety rule (Plan §11 R9.2):
        // Never download or run any installer in dev identity!
        if !identity::IS_FINAL {
            let msg = format!(
                "You have {current} (Rust dev preview). Release {} is on GitHub ({:.1} MB).\n\nDev builds only check and report updates — installers are never downloaded or run automatically.",
                release.version_text(),
                release.installer_size as f64 / 1_048_576.0
            );
            log.log_info(&format!(
                "Update available ({}); dev identity check-and-report only",
                release.version_text()
            ));
            GlassMessageBox::show(
                owner,
                appearance,
                &GlassMessageBoxOptions::new(&title, &msg).with_kind(GlassMessageKind::Info),
            );
            return;
        }

        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let install = can_install_in_place(identity::IS_FINAL, is_portable, &exe_dir);
        let msg = if install {
            format!(
                "You have {current}. Updating downloads {:.1} MB, closes GlassFolders and opens it again. Your folders and settings are kept.",
                release.installer_size as f64 / 1_048_576.0
            )
        } else {
            format!(
                "You have {current}. This copy was not set up by the installer, so download the new version from its release page."
            )
        };
        let answer = GlassMessageBox::show(
            owner,
            appearance,
            &GlassMessageBoxOptions::new(&title, &msg)
                .with_buttons(GlassMessageButtons::YesNo)
                .with_kind(GlassMessageKind::Question)
                .with_labels(if install { "Update now" } else { "Open page" }, "Later"),
        );
        if answer != GlassMessageResult::Yes {
            return;
        }

        if !install {
            let req = LaunchRequest {
                file_name: release.page.clone(),
                arguments: None,
                working_directory: None,
            };
            let _ = ShellLauncher.launch(&req);
            return;
        }

        log.log_info(&format!("Downloading update {}", release.version_text()));
        self.start_download(
            WinHttpUpdateClient,
            release.clone(),
            updates_dir.to_path_buf(),
            identity::IS_FINAL,
            notify,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeUpdateClient {
        latest: Result<Option<ReleaseInfo>, String>,
        checksums: String,
        installer_bytes: Vec<u8>,
    }

    impl UpdateClient for FakeUpdateClient {
        fn fetch_latest(&self) -> Result<Option<ReleaseInfo>, String> {
            self.latest.clone()
        }

        fn fetch_checksums(&self, _url: &str) -> Result<String, String> {
            Ok(self.checksums.clone())
        }

        fn download_installer(
            &self,
            _url: &str,
            dest: &Path,
            max_bytes: u64,
        ) -> Result<(), String> {
            if self.installer_bytes.len() as u64 > max_bytes {
                return Err("The download is larger than the release says.".to_owned());
            }
            std::fs::write(dest, &self.installer_bytes).map_err(|e| e.to_string())
        }
    }

    fn sample_release(size: i64) -> ReleaseInfo {
        ReleaseInfo {
            version: Version::try_parse("2.0.0").unwrap(),
            page: "https://github.com/Riekie3/Folder-Organizer/releases/tag/v2.0.0".to_owned(),
            installer: "https://github.com/Riekie3/Folder-Organizer/releases/download/v2.0.0/GlassFolders-Setup-2.0.0.exe".to_owned(),
            checksums: "https://github.com/Riekie3/Folder-Organizer/releases/download/v2.0.0/SHA256SUMS.txt".to_owned(),
            installer_size: size,
        }
    }

    #[test]
    fn the_exe_file_carries_the_app_version() {
        let rc = include_str!("../app.rc");
        let version = env!("CARGO_PKG_VERSION");
        let numbers = format!("{},0", version.replace('.', ","));
        assert!(rc.contains(&format!("FILEVERSION {numbers}")));
        assert!(rc.contains(&format!("PRODUCTVERSION {numbers}")));
        assert!(rc.contains(&format!("\"FileVersion\", \"{version}\"")));
        assert!(rc.contains(&format!("\"ProductVersion\", \"{version}\"")));
    }

    #[test]
    fn can_install_in_place_always_false_in_dev_or_portable_or_without_uninstaller() {
        let dir = std::env::temp_dir().join(format!("gf-r92-unins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Missing unins000.exe -> false even if final.
        assert!(!can_install_in_place(true, false, &dir));
        // Present unins000.exe -> still false in dev identity or portable mode.
        std::fs::write(dir.join("unins000.exe"), b"stub").unwrap();
        assert!(!can_install_in_place(false, false, &dir));
        assert!(!can_install_in_place(true, true, &dir));
        assert!(can_install_in_place(true, false, &dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn evaluate_check_and_duplicate_offer_suppression_match_csharp() {
        let cur = Version::try_parse("1.4.0").unwrap();
        let rel = sample_release(1024);

        assert_eq!(
            evaluate_check(cur, Ok(Some(rel.clone()))),
            UpdateOutcome::Available {
                release: rel.clone(),
                current: "1.4.0".to_owned()
            }
        );
        assert_eq!(
            evaluate_check(Version::try_parse("2.0.0").unwrap(), Ok(Some(rel.clone()))),
            UpdateOutcome::UpToDate {
                current: "2.0.0".to_owned()
            }
        );
        assert_eq!(evaluate_check(cur, Ok(None)), UpdateOutcome::Unreadable);
        assert_eq!(
            evaluate_check(cur, Err("offline".to_owned())),
            UpdateOutcome::Error("offline".to_owned())
        );

        let mut ctrl = UpdateController::new();
        assert!(ctrl.should_present_offer(false, rel.version));
        // Second automatic check for same version is suppressed.
        assert!(!ctrl.should_present_offer(false, rel.version));
        // Manual check always presents.
        assert!(ctrl.should_present_offer(true, rel.version));
    }

    #[test]
    fn download_and_verify_blocks_in_dev_identity_and_enforces_sha256_and_size_cap() {
        let dir = std::env::temp_dir().join(format!("gf-r92-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // NIST FIPS 180-4 SHA-256("abc") test vector.
        let payload = b"abc".to_vec();
        let sha256_abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let release = sample_release(payload.len() as i64);
        let good_client = FakeUpdateClient {
            latest: Ok(Some(release.clone())),
            checksums: format!("{sha256_abc}  {}\n", release.installer_name()),
            installer_bytes: payload.clone(),
        };

        // Dev identity guard blocks downloads unconditionally.
        let blocked = download_and_verify(&good_client, &release, &dir, false);
        assert!(blocked.is_err());
        assert!(!dir.exists());

        // With allow_download=true, valid SHA-256 succeeds.
        let ok_path = download_and_verify(&good_client, &release, &dir, true).unwrap();
        assert!(ok_path.is_file());

        // Mismatched SHA-256 deletes the downloaded file and returns C#'s error message.
        let bad_client = FakeUpdateClient {
            latest: Ok(Some(release.clone())),
            checksums: format!(
                "0000000000000000000000000000000000000000000000000000000000000000  {}\n",
                release.installer_name()
            ),
            installer_bytes: payload.clone(),
        };
        let err = download_and_verify(&bad_client, &release, &dir, true).unwrap_err();
        assert!(err.contains("does not match the release's checksum"));
        assert!(!ok_path.exists());

        // Oversized download is rejected.
        let small_rel = sample_release(2);
        let err_sz = download_and_verify(&good_client, &small_rel, &dir, true).unwrap_err();
        assert!(err_sz.contains("larger than the release says"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_runs_in_the_background_and_leaves_its_result() {
        let dir = std::env::temp_dir().join(format!("gf-update-bg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let release = sample_release(3);
        let client = FakeUpdateClient {
            latest: Ok(None),
            checksums: String::new(),
            installer_bytes: b"abc".to_vec(),
        };
        // A real hidden window: a null one would post to this test's own thread.
        let window = gf_win::message_window::MessageWindow::create().unwrap();
        let mut ctrl = UpdateController::new();
        ctrl.start_download(client, release, dir.clone(), true, (window.hwnd(), 0x8000));
        assert!(ctrl.busy);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let result = loop {
            if let Some(result) = ctrl.downloaded.lock().unwrap().take() {
                break result;
            }
            assert!(std::time::Instant::now() < deadline, "download never ended");
            thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(result.unwrap_err().contains("checksum"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
