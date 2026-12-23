// SPDX-License-Identifier: AGPL-3.0-only

// Release builds on Windows are GUI apps: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod autostart;
mod config_watcher;
mod links;
mod settings_init;
mod tray;

use ml_themes::AppearanceManager;

/// The release this binary is: `GIT_RELEASE_TAG` at build time (`v<semver>`, set by
/// `script/build-portable.*`), else the crate version marked as a development build. The
/// packaging scripts look for this string in the built binary, so archive names can't lie.
const VERSION: &str = match option_env!("GIT_RELEASE_TAG") {
    Some(tag) => tag,
    None => concat!("v", env!("CARGO_PKG_VERSION"), "-dev"),
};
use warpui::{AddWindowOptions, SingletonEntity as _, platform};

fn main() -> anyhow::Result<()> {
    // A text extraction worker (MatterLite.md §8.6): one file, then exit; no logging, no UI.
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new(ml_extract::WORKER_FLAG)) {
        std::process::exit(ml_extract::worker_main(args));
    }
    // Attachments are parsed in workers: this executable run with that flag.
    if let Some(worker) = ml_extract::Worker::current_exe() {
        ml_extract::set_worker(worker);
    }
    // `--register-links`: make this executable the handler of `mmauth://` links (done anyway
    // when an SSO login starts), then stop.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--register-links")) {
        let exe = std::env::current_exe()?;
        return ml_links::register(&exe).map_err(anyhow::Error::msg);
    }
    // One instance per data folder: when another runs, it takes this start's link
    // (`mmauth://`, M8 step 3a) or shows its window, and this process stops before it logs
    // anything. The lock is held until the process exits.
    let (startup_link, _instance) = match links::start() {
        links::Start::Elsewhere => return Ok(()),
        links::Start::Here { lock, link } => (link, lock),
    };
    let log_dir = warp_core::paths::logs_dir();
    if let Err(err) = ml_logging::init(&log_dir) {
        // Without a log file, still log to stderr.
        eprintln!("Logging to {} failed: {err:#}", log_dir.display());
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    }
    log::info!("MatterLite {VERSION} starting");
    warp_core::features::init();
    match warp_core::paths::portable_root() {
        Some(root) => log::info!("Portable mode: data in {}", root.display()),
        None => log::info!("Config in {}", warp_core::paths::config_dir().display()),
    }

    let callbacks = platform::AppCallbacks {
        on_os_appearance_changed: Some(Box::new(|ctx| {
            AppearanceManager::handle(ctx).update(ctx, |manager, ctx| {
                manager.refresh_theme_state(ctx);
            });
        })),
        on_become_active: Some(Box::new(|ctx| ml_chat::set_window_active(ctx, true))),
        on_resigned_active: Some(Box::new(|ctx| ml_chat::set_window_active(ctx, false))),
        // A desktop notification opens its chat or thread.
        on_notification_clicked: Some(Box::new(ml_chat::notification_clicked)),
        // macOS hands a bundle's links here.
        on_open_urls: Some(Box::new(links::open_urls)),
        // The maximize/restore button follows the window's state.
        on_window_resized: Some(Box::new(ml_workspace::window_resized)),
        // Saves the WebSocket resume state and flushes the cache; removes the tray icon (a
        // process that exits with it leaves a dead icon behind on Windows) and the file that
        // tells later processes where to send links.
        on_will_terminate: Some(Box::new(|ctx| {
            ml_chat::shutdown(ctx);
            tray::shutdown(ctx);
            ml_links::unpublish(&links::file());
        })),
        // Closing the window hides it in the tray when `window.close_to_tray` is on.
        on_should_close_window: Some(Box::new(tray::should_close_window)),
        // One window: closing it quits (on macOS too, until there is a way to reopen it).
        on_window_will_close: Some(Box::new(|_, ctx| {
            if ctx.window_ids().next().is_none() {
                ctx.terminate_app(platform::TerminationMode::Cancellable, None);
            }
        })),
        ..Default::default()
    };
    #[allow(unused_mut)]
    let mut app = platform::AppBuilder::new(callbacks, Box::new(assets::Assets), None);
    #[cfg(windows)]
    set_app_user_model_id(&mut app);
    app.run(|ctx| {
        settings_init::init(ctx);
        if let Err(err) = ml_themes::appearance::register(&assets::Assets, ctx) {
            log::error!("Couldn't set up fonts and themes: {err:#}");
            ctx.terminate_app(warpui::platform::TerminationMode::ForceTerminate, None);
            return;
        }
        config_watcher::init(ctx);
        register_secure_storage(ctx);
        ml_editor::init(ctx);
        ml_themes::theme_chooser::init(ctx);
        ml_themes::theme_creator_dialog::init(ctx);
        ml_themes::theme_editor::init(ctx);
        ml_workspace::init(ctx);
        ml_chat::init(ctx);
        ml_chat::settings_pages::set_app_version(VERSION);
        // After every binding is registered: puts the keys from `keybindings.yaml` on them.
        ml_workspace::keybindings::init(ctx);
        tray::init(ctx);
        autostart::init(ctx);
        let hidden = autostart::started_at_login() && tray::starts_hidden(ctx);
        let (window, _) = ctx.add_window(
            AddWindowOptions {
                title: Some(format!("MatterLite {VERSION}")),
                start_hidden: hidden,
                icon: tray::window_icon(),
                ..Default::default()
            },
            ml_chat::RootView::new,
        );
        if hidden {
            tray::started_hidden(window, ctx);
        }
        ml_chat::restore_session(ctx);
        links::init(startup_link, ctx);
    })?;
    Ok(())
}

/// Windows attributes toasts (and taskbar grouping) to the process's AppUserModelID. An
/// unpackaged app without a Start menu shortcut, like the portable build, has its toasts
/// dropped unless the id is registered for the user (`HKCU\Software\Classes\AppUserModelId`,
/// as portable Firefox does); otherwise they would come from "Windows PowerShell".
#[cfg(windows)]
fn set_app_user_model_id(app: &mut platform::AppBuilder) {
    use warpui::platform::windows::AppBuilderExt as _;
    const APP_ID: &str = "MatterLite";
    let registered = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}"))
        .and_then(|(key, _)| key.set_value("DisplayName", &"MatterLite"));
    if let Err(err) = registered {
        log::warn!("Couldn't register the app for notifications: {err}");
    }
    app.set_app_user_model_id(APP_ID.to_owned());
}

/// Session tokens (MatterLite.md §9): the Keychain on macOS, the Secret Service on Linux (none
/// running: log in on every start), DPAPI-encrypted files in `state/secure/` on Windows.
fn register_secure_storage(ctx: &mut warpui::AppContext) {
    #[cfg(windows)]
    {
        // The store writes its files without creating the directory.
        let dir = warp_core::paths::secure_state_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            log::error!("Can't create {}: {err}", dir.display());
        }
        warpui_extras::secure_storage::register_with_dir(SECURE_STORAGE_SERVICE, dir, ctx);
    }
    #[cfg(not(windows))]
    warpui_extras::secure_storage::register(SECURE_STORAGE_SERVICE, ctx);
}

const SECURE_STORAGE_SERVICE: &str = "MatterLite";
