// SPDX-License-Identifier: AGPL-3.0-only

//! MatterLite's chat models and views on top of the sync engine (`mm_sync`) and the window
//! shell (`ml_workspace`): the signed-in [`Session`], the login screen and the window root.

mod a11y;
mod account_form;
pub mod account_theme;
mod activity;
mod activity_pane;
mod attachments;
mod bookmarks;
pub mod calendar;
mod calendar_view;
mod channel_info;
mod channel_pane;
mod channel_view;
pub mod chats;
mod chats_view;
mod clip_width;
pub mod composer;
mod composer_view;
mod dialog_form;
mod dialog_view;
mod edit_history;
mod embed_cards;
mod emoji_picker;
mod file_cards;
mod files_explorer;
mod files_pane;
mod format;
mod formatting_bar;
pub mod history;
mod history_pane;
mod label_editor;
mod llm_editor;
mod login_view;
mod map_wrap;
mod math;
mod message;
mod message_copy;
mod message_selection;
mod modified_click;
mod month_grid;
pub mod notifications;
pub mod outline;
#[cfg(test)]
mod perf_tests;
mod post_menu;
mod root_view;
mod schedule;
mod schedule_dialog;
mod search_pane;
mod search_suggest;
mod selected_row;
pub mod session;
pub mod settings;
mod settings_account;
mod settings_files;
pub mod settings_pages;
mod settings_profile;
mod settings_security;
mod settings_shortcuts;
mod settings_storage;
mod settings_sync;
mod settings_themes;
mod settings_view;
mod slash;
mod steady_text;
mod switcher_view;
mod table;
pub mod tabs;
mod text_selection;
mod text_with_tools;
pub mod timeline;
mod timeline_list;
pub mod unread_mark;

pub use chats_view::{ChatsAction, ChatsEvent, ChatsView};
pub use login_view::{LoginAction, LoginView};
pub use root_view::{RootAction, RootView};
pub use session::{Session, SessionEvent, SessionState};

/// Registers the session model and the keybindings. Secure storage must be registered first.
pub fn init(app: &mut warpui::AppContext) {
    settings::ChatSettings::register(app);
    settings::SenseSettings::register(app);
    settings::HistorySettings::register(app);
    settings::OfflineSettings::register(app);
    app.add_singleton_model(|ctx| {
        let mut session = Session::new(warp_core::paths::servers_dir());
        session.watch_settings(ctx);
        session.watch_activity(ctx);
        session
    });
    app.add_singleton_model(account_theme::AccountThemeFollower::new);
    app.add_singleton_model(|_| unread_mark::UnreadMark::default());
    root_view::init(app);
    channel_view::init(app);
    channel_pane::init(app);
    activity_pane::init(app);
    chats_view::init(app);
    files_pane::init(app);
    search_pane::init(app);
    composer_view::init(app);
    schedule_dialog::init(app);
    history_pane::init(app);
    edit_history::init(app);
    settings_view::init(app);
    ml_file_views::init(app);
}

/// Opens the most recently used account if its login is saved (call once the window exists,
/// so its first frame isn't held up by the cache).
pub fn restore_session(app: &mut warpui::AppContext) {
    use warpui::SingletonEntity as _;
    Session::handle(app).update(app, |session, ctx| session.restore(ctx));
}

/// Stops the sync engine, saving its state (at quit).
pub fn shutdown(app: &mut warpui::AppContext) {
    use warpui::SingletonEntity as _;
    Session::handle(app).update(app, |session, _| session.shutdown());
}

/// A desktop notification was clicked (`AppCallbacks::on_notification_clicked`): its chat or
/// thread opens, in its account (shown first if it wasn't, M8 step 2c). A notification of an
/// account no longer signed in does nothing.
pub fn notification_clicked(
    response: warpui::notification::NotificationResponse,
    app: &mut warpui::AppContext,
) {
    use warpui::SingletonEntity as _;
    let Some(target) = response.data().and_then(notifications::Target::decode) else {
        return;
    };
    Session::handle(app).update(app, |session, ctx| {
        if session.show(&target.account, ctx) {
            ctx.emit(SessionEvent::NotificationClicked(target));
        }
    });
}

/// An `mmauth://` link came from the OS (M8 step 3a); the session decides what it is for.
pub fn link_received(link: ml_links::Link, app: &mut warpui::AppContext) {
    use warpui::SingletonEntity as _;
    Session::handle(app).update(app, |session, ctx| session.on_link(link, ctx));
}

/// The window became active or inactive: chats are marked read only while it is active.
pub fn set_window_active(app: &mut warpui::AppContext, active: bool) {
    use warpui::SingletonEntity as _;
    Session::handle(app).update(app, |session, _| session.set_window_focused(active));
}
