#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod engine;
mod voice;

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use moonrise_adapters::store::Store;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::commands::App;

const TALK: &str = "Ctrl+Alt+Period";

fn open_panel(app: &AppHandle, page: &str) {
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = app.emit("page", page);
        let _ = panel.show();
        let _ = panel.set_focus();
    }
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let item = |id: &str, label: &str| MenuItem::with_id(app, id, label, true, None::<&str>);
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &item("mute", "Mute or unmute")?,
            &item("stop", "Stop everything    Ctrl+Alt+Esc")?,
            &separator,
            &item("models", "Models")?,
            &item("permissions", "Permissions")?,
            &item("activity", "Activity")?,
            &item("settings", "Settings")?,
            &item("setup", "Check setup")?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit Moonrise")?,
        ],
    )?;
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip(format!("Moonrise. Hold {TALK} to talk."))
        .on_menu_event(|app, event| match event.id.as_ref() {
            "mute" => app.state::<App>().toggle_mute(app),
            "stop" => app.state::<App>().engine.stop(),
            "quit" => app.exit(0),
            page => open_panel(app, page),
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let local = app.path().local_data_dir()?.join("Moonrise");
    let models = local.join("models");
    std::fs::create_dir_all(&models)?;
    let database = local.join("moonrise.db");
    let store = Store::open(&database)?;
    let config = store.config()?;
    if let Err(error) = commands::autostart(app.handle(), config.autostart) {
        eprintln!("could not set start with Windows: {error}");
    }
    let executor = std::env::current_exe()?.with_file_name("moonrise-executor.exe");
    let handle = app.handle().clone();
    let engine = engine::start(
        handle.clone(),
        config.clone(),
        Store::open(&database)?,
        executor,
    )?;
    let voice = voice::start(
        handle.clone(),
        engine.clone(),
        models.clone(),
        config.speech_model.clone(),
    );
    voice.use_microphone(config.microphone.clone());
    voice.wake_for(commands::wake_name(&config));
    app.manage(App {
        engine,
        voice,
        store: Mutex::new(store),
        models,
        muted: AtomicBool::new(false),
    });
    tray(&handle)?;
    let talk = handle.global_shortcut().on_shortcut(TALK, |app, _, event| {
        let state = app.state::<App>();
        if state.muted.load(Ordering::SeqCst) {
            return;
        }
        match event.state {
            ShortcutState::Pressed => state.voice.press(),
            ShortcutState::Released => state.voice.release(),
        }
    });
    if let Err(error) = talk {
        eprintln!("could not register {TALK}: {error}");
    }
    Ok(())
}

fn main() -> Result<(), tauri::Error> {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            open_panel(app, "settings");
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![
            commands::initial,
            commands::confirm,
            commands::pick,
            commands::deny,
            commands::speaking,
            commands::stop,
            commands::fit,
            commands::save,
            commands::choose_folder,
            commands::microphones,
            commands::use_microphone,
            commands::activity,
            commands::usage,
            commands::models,
            commands::clipboard_model,
            commands::pull,
            commands::delete_model,
            commands::health,
            commands::check_update,
            commands::install_update,
            #[cfg(debug_assertions)]
            commands::debug_heard,
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "panel"
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(setup)
        .run(tauri::generate_context!())
}
