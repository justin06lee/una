//! Una desktop app: menu-bar dictation client built on tauri v2.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_state;
mod commands;
mod corrections;
mod effects;
mod events;
mod history;
mod hotkey;
mod sounds;
mod tray;
#[cfg(target_os = "macos")]
mod updater;
mod windows;

use std::sync::{Arc, Mutex, OnceLock, RwLock};

use tauri::Manager;
use una_core::audio::{AudioEngine, AudioResult, AudioSettings};
use una_core::net::ApiClient;
use una_core::state::{Command, Controller, Event, HotkeyMode, Snapshot};

use app_state::AppState;

/// Passed by the login item, so a launch at login doesn't pop the window up.
const AUTOSTART_FLAG: &str = "--autostart";

fn main() {
    // WebKitGTK's DMA-BUF renderer draws blank or garbled windows on NVIDIA
    // (Jetson/Tegra included) and on X servers without GBM. Set before any
    // thread starts; a value the user already exported wins.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let mut config = una_core::config::load_or_create().unwrap_or_else(|e| {
        tracing::warn!("could not load config ({e}); using defaults");
        una_core::config::Config::default()
    });
    let binding = hotkey::canonical_binding(&config.hotkey.binding);
    if binding != config.hotkey.binding {
        tracing::info!(
            "hotkey {:?} is really {binding:?}; saving that",
            config.hotkey.binding
        );
        config.hotkey.binding = binding;
        if let Err(e) = una_core::config::save(&config) {
            tracing::warn!("could not save the repaired hotkey: {e}");
        }
    }

    // The audio worker needs to report results into the controller, but the
    // controller is spawned later (it needs tauri's async runtime): bridge
    // through a OnceLock.
    let controller_cell: Arc<OnceLock<una_core::state::ControllerHandle>> =
        Arc::new(OnceLock::new());

    let audio_settings = AudioSettings {
        input_device: config.audio.input_device.clone(),
        prefer_builtin: config.audio.prefer_builtin,
    };
    let audio_cell = controller_cell.clone();
    let engine = Arc::new(AudioEngine::spawn(
        audio_settings,
        Box::new(move |result| {
            let Some(controller) = audio_cell.get() else {
                return;
            };
            match result {
                AudioResult::Finalized(f) => controller.event(Event::AudioFinalized {
                    session: f.session,
                    wav: f.wav,
                    duration: f.duration,
                }),
                AudioResult::Failed { session, message } => {
                    tracing::warn!("recording failed: {message}");
                    controller.event(Event::AudioFailed {
                        session,
                        message,
                        at: std::time::Instant::now(),
                    })
                }
            }
        }),
    ));

    let launched_at_login = std::env::args().any(|a| a == AUTOSTART_FLAG);
    let mode = HotkeyMode::parse(&config.hotkey.mode);
    let config = Arc::new(RwLock::new(config));

    #[cfg(target_os = "macos")]
    let install_update = std::env::args().any(|a| a == updater::INSTALL_FLAG);

    let builder = tauri::Builder::default();
    // Self-update (macOS): tauri-plugin-updater, plus dialogs to ask first.
    #[cfg(target_os = "macos")]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init());
    builder
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // A second launch just brings up the main window.
            history::open(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![AUTOSTART_FLAG]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    match event.state() {
                        tauri_plugin_global_shortcut::ShortcutState::Pressed => {
                            state.controller.command(Command::HotkeyDown);
                        }
                        tauri_plugin_global_shortcut::ShortcutState::Released => {
                            state.controller.command(Command::HotkeyUp);
                        }
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::set_config,
            commands::discover_servers,
            commands::health_check,
            commands::permissions_status,
            commands::prompt_accessibility,
            commands::retry_last,
            commands::test_record,
            commands::audio_devices,
            commands::hotkey_capture_supported,
            commands::capture_hotkey,
            commands::cancel_hotkey_capture,
            commands::fn_key_action,
            commands::open_keyboard_settings,
            commands::probe_endpoints,
            commands::correction_pending,
            commands::correction_audio,
            commands::correction_submit,
            commands::correction_dismiss,
            commands::review_queue,
            commands::review_audio,
            commands::review_submit,
            commands::review_close,
            commands::fixup_text,
            commands::yagami_inventory,
            commands::open_history,
            commands::open_settings,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // The HUD pill is created (and, in pill mode, shown) up front;
            // settings stays hidden until requested.
            let pill = config.read().unwrap().ui.hud_mode != "flash";
            windows::create_hud(&handle, pill)?;
            windows::create_settings(&handle)?;
            windows::create_correction(&handle)?;
            windows::create_review(&handle)?;

            // One resolver shared by the dictation path and the settings
            // window, so both agree on which endpoint is live.
            let endpoints = Arc::new(una_core::endpoint::EndpointResolver::new(ApiClient::new()));

            // Controller actor with the tauri effect runner.
            let runner = effects::TauriEffects::new(
                handle.clone(),
                engine.clone(),
                ApiClient::new(),
                config.clone(),
                endpoints.clone(),
            );
            // Controller::spawn needs a tokio runtime context; setup runs on
            // the main thread, so enter tauri's runtime for the spawn.
            let controller = tauri::async_runtime::block_on(async {
                Controller::spawn(
                    mode,
                    Box::new(runner),
                    Box::new(|| {
                        let (_, wav) = una_core::spool::latest().ok().flatten()?;
                        let duration = una_core::audio::wav_duration(&wav)?;
                        Some((wav, duration))
                    }),
                )
            });
            let _ = controller_cell.set(controller.clone());

            let state = AppState {
                controller: controller.clone(),
                engine: engine.clone(),
                api: ApiClient::new(),
                config: config.clone(),
                endpoints: endpoints.clone(),
                tray_toggle: Mutex::new(None),
                last_snapshot: Arc::new(Mutex::new(Snapshot::Idle)),
                last_dictation: Mutex::new(None),
                pending_correction: Arc::new(Mutex::new(None)),
                recent_paste: Mutex::new(None),
                recent_dictation: Mutex::new(None),
            };
            app.manage(state);

            // Tray, hotkey, IPC socket, event forwarders.
            tray::setup(&handle)?;
            let binding = config.read().unwrap().hotkey.binding.clone();
            if let Err(e) = hotkey::apply(&handle, &binding) {
                tracing::warn!("could not register hotkey {binding:?}: {e}");
            }
            events::spawn_forwarders(handle.clone());
            #[cfg(unix)]
            {
                let ipc_controller = controller.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = una_core::ipc::serve(ipc_controller).await {
                        tracing::warn!("ipc server exited: {e}");
                    }
                });
            }

            // Login items written before the flag existed launch without
            // it; rewrite them so a login launch stays quiet.
            {
                use tauri_plugin_autostart::ManagerExt as _;
                let autolaunch = handle.autolaunch();
                if autolaunch.is_enabled().unwrap_or(false) {
                    if let Err(e) = autolaunch.enable() {
                        tracing::warn!("could not refresh the login item: {e}");
                    }
                }
            }

            // Opened by hand, Una opens its window like any app; started at
            // login, it just sits in the menu bar and the Dock.
            if !launched_at_login {
                history::open(&handle);
            }

            #[cfg(target_os = "macos")]
            updater::check_at_launch(&handle, install_update);

            // Ask for mic access on first run so the first dictation doesn't
            // stall on the permission dialog.
            let perms = una_platform::permissions();
            if perms.mic() == una_platform::PermissionState::Undetermined {
                perms.request_mic();
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building una")
        .run(|app, event| {
            // Clicking the Dock icon: bring the window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                windows::reopen(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
