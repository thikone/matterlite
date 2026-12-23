// SPDX-License-Identifier: AGPL-3.0-only

//! The tray icon (M7 step 3b): MatterLite's icon with its unread mark, a click to open the
//! window, a menu with Open and Quit, and closing the window to the tray when
//! `window.close_to_tray` is on. Built on `tray-icon`: the notification area on Windows, the
//! menu bar on macOS, a StatusNotifierItem over D-Bus on Linux (no GTK).

use futures::channel::mpsc;
use ml_chat::settings::ChatSettings;
use ml_chat::unread_mark::{UnreadMark, UnreadMarkEvent};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use warpui::platform::app::ApproveTerminateResult;
use warpui::platform::{TerminationMode, UnreadBadge};
use warpui::windowing::WindowManager;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity, WindowId};

mod icon;

/// What the tray asks the app to do (sent from the tray's own threads or window procedure).
enum Action {
    Open,
    Menu(MenuId),
}

/// The tray icon while it's shown, and whether the window was closed into it.
pub struct Tray {
    icon: Option<Shown>,
    /// The window was hidden by closing it to the tray.
    hidden: Option<WindowId>,
    /// Linux without a tray host: the icon would be invisible, so it isn't made.
    no_host: bool,
}

struct Shown {
    icon: TrayIcon,
    open: MenuId,
    quit: MenuId,
    badge: UnreadBadge,
}

impl Tray {
    fn new(ctx: &mut ModelContext<Self>) -> Self {
        let (sender, receiver) = mpsc::unbounded();
        let clicks = sender.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = clicks.unbounded_send(Action::Open);
            }
        }));
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            let _ = sender.unbounded_send(Action::Menu(event.id));
        })));
        ctx.spawn_stream_local(receiver, Self::on_action, |_, _| {});
        ctx.subscribe_to_model(&ChatSettings::handle(ctx), |tray, _, _, ctx| tray.sync(ctx));
        ctx.subscribe_to_model(
            &UnreadMark::handle(ctx),
            |tray, _, event, ctx| match event {
                UnreadMarkEvent::Changed => tray.sync(ctx),
            },
        );
        Self {
            icon: None,
            hidden: None,
            no_host: false,
        }
    }

    /// Shows, updates or removes the icon as the settings and the unread mark say.
    fn sync(&mut self, ctx: &mut ModelContext<Self>) {
        let wanted = *ChatSettings::as_ref(ctx).show_tray_icon;
        if !wanted {
            if self.icon.take().is_some() {
                log::info!("Tray icon removed");
            }
            // Nothing to bring the window back from: show it.
            self.show_window(ctx);
            return;
        }
        let badge = UnreadMark::as_ref(ctx).badge();
        match &mut self.icon {
            Some(shown) if shown.badge == badge => {}
            Some(shown) => {
                shown.badge = badge;
                if let Err(err) = shown.icon.set_icon(Some(icon::tray_icon(badge))) {
                    log::warn!("Couldn't update the tray icon: {err}");
                }
                let _ = shown.icon.set_tooltip(Some(tooltip(badge)));
            }
            None if self.no_host => {}
            None => match create(badge) {
                Ok(shown) => {
                    log::info!("Tray icon shown");
                    self.icon = Some(shown);
                }
                Err(err) => {
                    log::warn!("No tray icon: {err}");
                    self.no_host = true;
                }
            },
        }
    }

    fn on_action(&mut self, action: Action, ctx: &mut ModelContext<Self>) {
        match action {
            Action::Open => self.open_window(ctx),
            Action::Menu(id) => {
                let Some(shown) = &self.icon else {
                    return;
                };
                if id == shown.open {
                    self.open_window(ctx);
                } else if id == shown.quit {
                    ctx.terminate_app(TerminationMode::Cancellable, None);
                }
            }
        }
    }

    /// Brings the window back (from the tray, minimized or behind others) and focuses it.
    fn open_window(&mut self, ctx: &mut ModelContext<Self>) {
        self.hidden = None;
        if let Some(window) = ctx.window_ids().next() {
            WindowManager::as_ref(ctx).show_window_and_focus_app(window);
        }
    }

    fn show_window(&mut self, ctx: &mut ModelContext<Self>) {
        if let Some(window) = self.hidden.take() {
            WindowManager::as_ref(ctx).show_window_and_focus_app(window);
        }
    }

    /// Closing the window keeps the app in the tray: `window.close_to_tray` is on and the
    /// icon is actually shown (so there's a way back).
    fn keeps_running(&self, ctx: &AppContext) -> bool {
        self.icon.is_some() && *ChatSettings::as_ref(ctx).close_to_tray
    }
}

impl Entity for Tray {
    type Event = ();
}

impl SingletonEntity for Tray {}

/// Registers the tray model; the icon appears when `window.show_tray_icon` is on.
pub fn init(ctx: &mut AppContext) {
    let tray = ctx.add_singleton_model(Tray::new);
    tray.update(ctx, |tray, ctx| tray.sync(ctx));
}

/// Shows the window (also when it was closed to the tray) and brings the app to the front.
pub fn bring_to_front(ctx: &mut AppContext) {
    Tray::handle(ctx).update(ctx, |tray, ctx| tray.open_window(ctx));
}

/// The window's icon: the mark, on Linux (X11). Windows takes the executable's icon
/// (`build.rs`); macOS windows have none.
pub fn window_icon() -> Option<warpui::platform::WindowIcon> {
    if !cfg!(any(windows, target_os = "macos")) {
        const SIZE: usize = 64;
        Some(warpui::platform::WindowIcon {
            rgba: icon::mark::pixels(icon::mark::Badge::None, SIZE),
            width: SIZE as u32,
            height: SIZE as u32,
        })
    } else {
        None
    }
}

/// Started at login with `window.start_in_tray` on: the window starts in the tray, if the
/// icon is shown (else there would be no way to open it).
pub fn starts_hidden(ctx: &AppContext) -> bool {
    Tray::as_ref(ctx).icon.is_some() && *ChatSettings::as_ref(ctx).start_in_tray
}

/// The window was made hidden ([`starts_hidden`]): the tray's Open shows it.
pub fn started_hidden(window: WindowId, ctx: &mut AppContext) {
    Tray::handle(ctx).update(ctx, |tray, _| tray.hidden = Some(window));
    // macOS shows a new window anyway.
    if cfg!(target_os = "macos") {
        WindowManager::as_ref(ctx).hide_window(window);
    }
    log::info!("Started at login: the window stays in the tray");
}

/// Removes the icon before the app quits.
pub fn shutdown(ctx: &mut AppContext) {
    Tray::handle(ctx).update(ctx, |tray, _| tray.icon = None);
}

/// `AppCallbacks::on_should_close_window`: hide the window into the tray instead of closing
/// it, when that's on.
pub fn should_close_window(window: WindowId, ctx: &mut AppContext) -> ApproveTerminateResult {
    let tray = Tray::handle(ctx);
    if !tray.as_ref(ctx).keeps_running(ctx) {
        return ApproveTerminateResult::Terminate;
    }
    tray.update(ctx, |tray, _| tray.hidden = Some(window));
    WindowManager::as_ref(ctx).hide_window(window);
    log::info!("Window closed to the tray");
    ApproveTerminateResult::Cancel
}

fn tooltip(badge: UnreadBadge) -> String {
    match badge {
        UnreadBadge::None => "MatterLite".to_owned(),
        UnreadBadge::Dot => "MatterLite: unread messages".to_owned(),
        UnreadBadge::Count(1) => "MatterLite: 1 mention".to_owned(),
        UnreadBadge::Count(count) => format!("MatterLite: {count} mentions"),
    }
}

fn create(badge: UnreadBadge) -> anyhow::Result<Shown> {
    #[cfg(target_os = "linux")]
    if !linux_tray_host() {
        anyhow::bail!("the desktop shows no StatusNotifierItem icons");
    }
    let open = MenuItem::new("Open MatterLite", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])?;
    let icon = TrayIconBuilder::new()
        .with_id("matterlite")
        .with_icon(icon::tray_icon(badge))
        .with_tooltip(tooltip(badge))
        .with_title("MatterLite")
        .with_menu(Box::new(menu))
        // A left click opens the window; the menu is on the right button (on macOS, menu
        // bar items open their menu on any click).
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()?;
    Ok(Shown {
        icon,
        open: open.id().clone(),
        quit: quit.id().clone(),
        badge,
    })
}

/// Whether a StatusNotifierItem host runs (KDE, or GNOME with the AppIndicator extension).
/// Without one `tray-icon` would still "show" the icon, and closing to the tray would hide
/// the window for good.
#[cfg(target_os = "linux")]
fn linux_tray_host() -> bool {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::fdo::DBusProxy::new(&connection) else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from("org.kde.StatusNotifierWatcher") else {
        return false;
    };
    proxy.name_has_owner(name).unwrap_or(false)
}
