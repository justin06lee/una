//! Self-update from GitHub Releases (macOS).
//!
//! tauri-plugin-updater fetches `latest.json` from the repo's latest release,
//! downloads the `Una.app.tar.gz` it names, checks its minisign signature
//! against the public key in tauri.conf.json and swaps the app in place; una
//! then relaunches. An update whose signature doesn't verify is never
//! installed, wherever the manifest came from.
//!
//! Una checks a little after launch and from the tray's "Check for Updates…".
//! Either way it asks before installing. `--install-update` installs whatever
//! is newer without asking (for scripted installs), and `UNA_UPDATE_ENDPOINT`
//! points the check at another manifest (for testing an update end to end).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Install whatever is newer without asking, then relaunch.
pub const INSTALL_FLAG: &str = "--install-update";
/// Overrides the manifest URL from tauri.conf.json.
const ENDPOINT_ENV: &str = "UNA_UPDATE_ENDPOINT";
/// How long after launch the first check runs, so it never slows startup.
const LAUNCH_DELAY: Duration = Duration::from_secs(5);

/// One check (and one dialog) at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// At launch: ask if there's an update, say nothing otherwise.
    Launch,
    /// From the tray: always say what was found.
    Menu,
    /// `--install-update`: install without asking.
    Unattended,
}

/// The check a little after launch.
pub fn check_at_launch(app: &AppHandle, unattended: bool) {
    if cfg!(debug_assertions) && !unattended {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(LAUNCH_DELAY).await;
        run(
            app,
            if unattended {
                Mode::Unattended
            } else {
                Mode::Launch
            },
        )
        .await;
    });
}

/// The tray's "Check for Updates…".
pub fn check_from_menu(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(run(app, Mode::Menu));
}

async fn run(app: AppHandle, mode: Mode) {
    if BUSY.swap(true, Ordering::SeqCst) {
        tracing::info!("update check already running");
        return;
    }
    let found = check(&app).await;
    match found {
        Ok(Some(update)) => {
            tracing::info!(
                "update available: {} -> {}",
                update.current_version,
                update.version
            );
            if mode == Mode::Unattended {
                install(&app, update).await;
                BUSY.store(false, Ordering::SeqCst);
            } else {
                // BUSY is released once the dialog is answered.
                ask(&app, update);
            }
        }
        Ok(None) => {
            tracing::info!("una {} is up to date", app.package_info().version);
            if mode == Mode::Menu {
                tell(
                    &app,
                    MessageDialogKind::Info,
                    "Una is up to date",
                    &format!("Una {} is the latest version.", app.package_info().version),
                );
            }
            BUSY.store(false, Ordering::SeqCst);
        }
        Err(e) => {
            tracing::warn!("update check failed: {e}");
            if mode == Mode::Menu {
                tell(
                    &app,
                    MessageDialogKind::Warning,
                    "Couldn't check for updates",
                    &e.to_string(),
                );
            }
            BUSY.store(false, Ordering::SeqCst);
        }
    }
}

async fn check(app: &AppHandle) -> Result<Option<Update>, tauri_plugin_updater::Error> {
    let mut builder = app.updater_builder();
    if let Some(url) = std::env::var(ENDPOINT_ENV).ok().filter(|s| !s.is_empty()) {
        match url.parse::<tauri::Url>() {
            Ok(parsed) => {
                tracing::info!("checking for updates at {url} ({ENDPOINT_ENV})");
                builder = builder.endpoints(vec![parsed])?;
            }
            Err(e) => tracing::warn!("ignoring {ENDPOINT_ENV}={url:?}: {e}"),
        }
    }
    builder.build()?.check().await
}

fn ask(app: &AppHandle, update: Update) {
    let mut text = format!(
        "Una {} is available (you have {}). Install it and restart Una now?",
        update.version, update.current_version
    );
    if let Some(notes) = update
        .body
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        text.push_str("\n\n");
        text.push_str(notes);
    }
    let handle = app.clone();
    app.dialog()
        .message(text)
        .title("Una update")
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Install and Restart".into(),
            "Later".into(),
        ))
        .show(move |yes| {
            if !yes {
                BUSY.store(false, Ordering::SeqCst);
                return;
            }
            tauri::async_runtime::spawn(async move {
                install(&handle, update).await;
                BUSY.store(false, Ordering::SeqCst);
            });
        });
}

/// Download, verify, swap the app, relaunch. Only returns on failure.
async fn install(app: &AppHandle, update: Update) {
    let version = update.version.clone();
    match update.download_and_install(|_, _| {}, || {}).await {
        Ok(()) => {
            tracing::info!("installed una {version}; relaunching");
            app.restart();
        }
        Err(e) => {
            tracing::warn!("could not install una {version}: {e}");
            tell(
                app,
                MessageDialogKind::Error,
                "Update failed",
                &format!("Una {version} could not be installed: {e}"),
            );
        }
    }
}

fn tell(app: &AppHandle, kind: MessageDialogKind, title: &str, text: &str) {
    app.dialog()
        .message(text)
        .title(title)
        .kind(kind)
        .buttons(MessageDialogButtons::Ok)
        .show(|_| {});
}
