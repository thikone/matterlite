// SPDX-License-Identifier: AGPL-3.0-only

//! The window's root: the login screen while signed out, the workspace while signed in, and
//! the session's dialogs on top (account and logout, server reset, notices).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use ml_workspace::keybindings::{self, group};
use ml_workspace::{AccountBadge, Banner, ConnectionStatus, Workspace, WorkspaceEvent};
use mm_sync::{ConnectionState, ServerChange};
use ui_components::{Component as _, Options as _, button, dialog};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Align, Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Flex,
    Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect,
    Stack, Text,
};
use warpui::keymap::{Context, EditableBinding, FixedBinding};
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use ml_workspace::pane_tree::{Direction, PaneNode};
use ml_workspace::{ToolPanelTab, ViewPane};
use mm_sync::Command;

use ml_workspace::{TabBadge, TabLeading, TabSpec};
use mm_model::{ChannelId, PostId};
use mm_store::{Store, StoreDelta};
use settings::Setting as _;
use warp_core::ui::icons::Icon;

use crate::account_theme::AccountThemeFollower;
use crate::activity_pane::{ActivityEvent, ActivityPane};
use crate::channel_pane::{ChannelPane, ChannelPaneEvent};
use crate::channel_view::{ChannelEvent, ChannelView};
use crate::chats::{ChannelIcon, Presence};
use crate::chats_view::{ChatsEvent, ChatsView};
use crate::dialog_view::{DialogEvent, InteractiveDialog};
use crate::edit_history::{EditHistoryEvent, EditHistoryView};
use crate::files_pane::{FilesEvent, FilesPane};
use crate::format::format_size;
use crate::history_pane::{HistoryEvent, HistoryPane};
use crate::login_view::LoginView;
use crate::schedule_dialog::{ScheduleDialog, ScheduleDialogEvent};
use crate::search_pane::{SearchEvent, SearchPane};
use crate::session::{Active, Session, SessionEvent, SessionState};
use crate::settings::{ChatSettings, OpenFilesIn};
use crate::settings_pages::SettingsPage;
use crate::settings_view::{SettingsView, SettingsViewEvent};
use crate::switcher_view::{SwitcherEvent, SwitcherView};
use crate::tabs::{ChatKey, ChatTabs, DEFAULT_MAX_TABS, FileRole, FileTab, Tab, thread_title};

const DIALOG_WIDTH: f32 = 600.;
/// Errors shown at once, how long, and how wide.
const MAX_ERRORS: usize = 3;
const ERROR_TIME: Duration = Duration::from_secs(12);
const ERROR_WIDTH: f32 = 360.;
/// The switcher's distance from the top of the window.
const SWITCHER_TOP: f32 = 80.;
/// UI state key of the open tabs.
const TABS_KEY: &str = "tabs";
/// UI state key of the right panel: the open thread and the width.
const RIGHT_PANEL_KEY: &str = "right_panel";

/// The right panel as saved per account.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct SavedPanel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread: Option<mm_model::PostId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    width: Option<f32>,
    /// A file shown in the panel (`files.open_in`, M9 step 7a).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<FileTab>,
}
/// Keymap context while a dialog is open (Esc closes it).
const DIALOG_OPEN: &str = "Root_DialogOpen";
/// Keymap context while the image lightbox is open (Esc closes it, ←/→ step).
const LIGHTBOX_OPEN: &str = "Root_LightboxOpen";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootAction {
    /// Alt+↑/↓ (`delta` ±1), Alt+Shift+↑/↓ with `unread_only`.
    StepChat {
        delta: isize,
        unread_only: bool,
    },
    /// Ctrl/Cmd+K.
    OpenSwitcher,
    /// Ctrl+Alt+1…9: show the signed-in account with this number in the account menu.
    ShowAccount(usize),
    CloseDialog,
    LogOut {
        delete_data: bool,
    },
    ResolveServerChange(ServerChange),
    DismissNotice,
    DismissError,
    /// The "Saved …" card's links (M9 step 7b).
    ShowSavedInFolder,
    DismissSaved,
    /// Delete in the "Delete message" dialog.
    DeletePost,
    /// Restore in the "Restore this version?" dialog.
    RestoreVersion,
    /// Open in the "Open this file?" dialog (an executable).
    OpenFile,
    /// Close in the "Discard your changes?" dialog.
    DiscardAndClose,
    /// Delete theme in the "Delete this theme?" dialog (M9 step 6).
    DeleteTheme,
    /// The image lightbox: close it, or show the previous or next image.
    CloseLightbox,
    StepImage(isize),
    PauseSync,
    ResumeSync,
    /// The window buttons on the login screen.
    Window(ml_workspace::WindowButton),
    /// Ctrl/Cmd+= or Ctrl+Wheel up zooms in (`Some(true)`), Ctrl/Cmd+- or the wheel down
    /// out, Ctrl/Cmd+0 back to 100 % (`None`).
    Zoom(Option<bool>),
    /// Ctrl/Cmd+Shift+M: shows or hides MapWrap (`sense.show_map`).
    ToggleMap,
}

pub(crate) fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    let root = || id!("RootView") & !id!(DIALOG_OPEN);
    app.register_fixed_bindings([
        FixedBinding::new(
            "escape",
            RootAction::CloseDialog,
            id!("RootView") & id!(DIALOG_OPEN),
        ),
        FixedBinding::new(
            "escape",
            RootAction::CloseLightbox,
            id!("RootView") & id!(LIGHTBOX_OPEN),
        ),
        FixedBinding::new(
            "left",
            RootAction::StepImage(-1),
            id!("RootView") & id!(LIGHTBOX_OPEN),
        ),
        FixedBinding::new(
            "right",
            RootAction::StepImage(1),
            id!("RootView") & id!(LIGHTBOX_OPEN),
        ),
        // A second key for zooming in, as browsers have.
        FixedBinding::new("cmdorctrl-+", RootAction::Zoom(Some(true)), id!("RootView")),
    ]);
    let step = |name: &'static str, description: &str, keys: &str, delta, unread_only| {
        EditableBinding::new(
            name,
            keybindings::described(description),
            RootAction::StepChat { delta, unread_only },
        )
        .with_context_predicate(root())
        .with_group(group::CHATS)
        .with_key_binding(keys)
    };
    // The Calendar's own Ctrl+=/-/0 come first while it has the focus.
    let zoom = |name: &'static str, description: &str, keys: &str, zoom| {
        EditableBinding::new(
            name,
            keybindings::described(description),
            RootAction::Zoom(zoom),
        )
        .with_context_predicate(id!("RootView"))
        .with_group(group::WINDOW)
        .with_key_binding(keys)
    };
    app.register_editable_bindings([
        zoom("window:zoom_in", "Zoom in", "cmdorctrl-=", Some(true)),
        zoom("window:zoom_out", "Zoom out", "cmdorctrl--", Some(false)),
        zoom(
            "window:reset_zoom",
            "Actual size (100 %)",
            "cmdorctrl-0",
            None,
        ),
        EditableBinding::new(
            keybindings::SWITCHER,
            keybindings::described("Open the chat switcher"),
            RootAction::OpenSwitcher,
        )
        .with_context_predicate(root())
        .with_group(group::CHATS)
        .with_key_binding("cmdorctrl-k"),
        step("chats:previous", "Previous chat", "alt-up", -1, false),
        step("chats:next", "Next chat", "alt-down", 1, false),
        step(
            "chats:previous_unread",
            "Previous unread chat",
            "alt-shift-up",
            -1,
            true,
        ),
        step(
            "chats:next_unread",
            "Next unread chat",
            "alt-shift-down",
            1,
            true,
        ),
        EditableBinding::new(
            "chats:toggle_map",
            keybindings::described("Show or hide MapWrap"),
            RootAction::ToggleMap,
        )
        .with_context_predicate(root())
        .with_group(group::CHATS)
        .with_key_binding("cmdorctrl-shift-M"),
    ]);
    // AltGr is Ctrl+Alt on Windows, but the characters it types arrive as themselves (`{`,
    // `€`), so these don't take them.
    app.register_editable_bindings(keybindings::SHOW_ACCOUNT.into_iter().enumerate().map(
        |(index, name)| {
            let number = index + 1;
            EditableBinding::new(
                name,
                keybindings::described(format!("Show account {number}")),
                RootAction::ShowAccount(number),
            )
            .with_context_predicate(root())
            .with_group(group::WINDOW)
            .with_key_binding(format!("cmdorctrl-alt-{number}"))
        },
    ));
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Dialog {
    Account,
    DeletePost {
        post: PostId,
        replies: i64,
    },
    ReactionLimit,
    /// Open a file the system would run (§14.3).
    OpenExecutable(std::path::PathBuf),
    /// Close a file tab (or pane) whose edits weren't sent or saved; `tab`: the whole split
    /// tab it is in.
    DiscardEdits {
        file: mm_model::FileId,
        name: String,
        tab: bool,
    },
    /// Delete a custom theme (the theme chooser's delete button, M9 step 6).
    DeleteTheme(ml_themes::ThemeKind),
    /// Restore an earlier version of my post (`message`: that version's text).
    RestoreVersion {
        post: mm_model::PostId,
        version: mm_model::PostId,
        message: String,
    },
}

#[derive(Default)]
struct Buttons {
    sync: button::Button,
    log_out: button::Button,
    log_out_delete: button::Button,
    cancel: button::Button,
    start_fresh: button::Button,
    keep_cache: button::Button,
    ok: button::Button,
    delete: button::Button,
    restore: button::Button,
    dialog: dialog::Dialog,
}

pub struct RootView {
    login: ViewHandle<LoginView>,
    workspace: Option<ViewHandle<Workspace>>,
    chats: Option<ViewHandle<ChatsView>>,
    channel: Option<ViewHandle<ChannelView>>,
    /// The thread in the right panel.
    thread: Option<ViewHandle<ChannelView>>,
    /// The views of the open file tabs, and which one the workspace shows (none: the chat).
    file_views: HashMap<mm_model::FileId, ViewHandle<ml_file_views::FileView>>,
    /// File tabs showing "Downloading…": made anew when their file is ready (any other view
    /// keeps its state, edits included, whatever the pipeline reports).
    waiting_files: HashSet<mm_model::FileId>,
    /// The chat views of a split tab's further chat panes (M9 step 9): `channel` shows the
    /// first chat pane, these the next ones in order.
    pane_views: Vec<ViewHandle<ChannelView>>,
    /// The active tab's panes as last shown, and the focused one.
    shown_panes: Option<(PaneNode<ChatKey>, ChatKey)>,
    /// The chat, thread or file last read out to a screen reader (M9 step 10c).
    announced: Option<ChatKey>,
    /// A split asked for (Ctrl+Shift+D/E): the switcher's choice goes into a new pane there.
    split_direction: Option<Direction>,
    /// The workspace moved the focus to a pane already (a click, Ctrl+Alt+arrow).
    pane_focused_by_workspace: bool,
    /// The file the right panel shows instead of the thread (`files.open_in`, M9 step 7a).
    panel_file: Option<FileTab>,
    /// The image lightbox (§14.2): the chat's images and the one shown.
    lightbox: Option<Lightbox>,
    /// New versions of edited files being uploaded, by upload client id: the file's tab.
    versions: HashMap<String, FileTab>,
    /// A post's edit history, shown in the right panel instead of the thread.
    edit_history: Option<ViewHandle<EditHistoryView>>,
    channel_pane: Option<ViewHandle<ChannelPane>>,
    activity: Option<ViewHandle<ActivityPane>>,
    history: Option<ViewHandle<HistoryPane>>,
    files: Option<ViewHandle<FilesPane>>,
    search: Option<ViewHandle<SearchPane>>,
    /// An integration's dialog over the window (`open_dialog`), or a menu's picker.
    interactive: Option<ViewHandle<InteractiveDialog>>,
    /// The custom time dialog of a composer's schedule menu (ReportedIssues.md COMP-003), and
    /// the chat it was opened from.
    schedule: Option<(ViewHandle<ScheduleDialog>, ViewHandle<ChannelView>)>,
    /// The menu the open picker chooses for; none for an integration's dialog.
    picker: Option<Picker>,
    /// "Create new theme from image" over the window (M9 step 6).
    theme_creator: Option<ViewHandle<ml_themes::theme_creator_dialog::ThemeCreatorDialog>>,
    /// Files opened from the Files tab, waiting for their download, and what then.
    files_opening: HashMap<mm_model::FileId, (mm_model::FileInfo, Then)>,
    switcher: Option<ViewHandle<SwitcherView>>,
    switcher_open: bool,
    /// The Settings tab's view while the tab is open (M9). It belongs to the window, not to an
    /// account: it stays when another account is shown.
    settings: Option<ViewHandle<SettingsView>>,
    /// The Settings tab was the one shown, kept while no workspace is (the login screen of
    /// "Add an account…").
    settings_shown: bool,
    tabs: ChatTabs,
    /// The saved tabs are restored once the store holds the account's chats.
    tabs_restored: bool,
    /// The chat the engine was last told to open.
    open_channel: Option<ChannelId>,
    dialog: Option<Dialog>,
    buttons: Buttons,
    /// The connection as last seen, when the next reconnect is due, and whether the
    /// connection was up this session (so "Reconnecting…" isn't shown at start).
    connection: Option<ConnectionState>,
    retry_at: Option<Instant>,
    was_online: bool,
    /// A one-second tick runs while a countdown is shown.
    ticking: bool,
    /// What the banner's link does.
    banner_action: Option<Command>,
    /// Errors to show (newest last), each dismissed by hand or after a while.
    errors: Vec<String>,
    errors_shown: u64,
    error_close: MouseStateHandle,
    /// A file just saved into the download folder (`files.download_folder`), shown for a
    /// while with "Show in folder".
    saved: Option<std::path::PathBuf>,
    saved_shown: u64,
    saved_folder: MouseStateHandle,
    saved_close: MouseStateHandle,
    window: warpui::WindowId,
    window_buttons: ml_workspace::WindowButtonStates,
    /// The mark last put on the taskbar button or dock icon.
    app_badge: warpui::platform::UnreadBadge,
    /// Trackpad pixels of Ctrl+Wheel not yet a zoom level.
    zoom_wheel: Rc<Cell<f32>>,
}

impl RootView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&ChatSettings::handle(ctx), |me, _, _, ctx| {
            me.update_app_badge(ctx)
        });
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::StateChanged => {
                me.on_state_changed(ctx);
                me.update_app_badge(ctx);
            }
            SessionEvent::StatusChanged => {
                me.restore_tabs(ctx);
                me.on_status_changed(ctx);
            }
            SessionEvent::Reloaded => {
                me.update_app_badge(ctx);
                me.restore_tabs(ctx);
                me.drop_gone_tabs(ctx);
                me.sync_tabs(ctx);
                me.update_activity_badge(ctx);
            }
            SessionEvent::TypingChanged => me.sync_tabs(ctx),
            SessionEvent::File(
                crate::session::FileEvent::Thumbnail(_) | crate::session::FileEvent::Ready { .. },
            ) if me.lightbox.is_some() => {
                // A better image for the lightbox.
                ctx.notify();
                if let SessionEvent::File(crate::session::FileEvent::Ready { id, path }) = event {
                    me.reload_file_tab(id, ctx);
                    me.open_requested(id, path, ctx);
                }
            }
            SessionEvent::File(crate::session::FileEvent::Ready { id, path }) => {
                me.reload_file_tab(id, ctx);
                me.open_requested(id, path, ctx);
            }
            SessionEvent::File(crate::session::FileEvent::Failed { id, error }) => {
                if let Some((info, _)) = me.files_opening.remove(id) {
                    me.show_error(format!("Couldn't open {}: {error}", info.name), ctx);
                }
            }
            SessionEvent::Upload(event) => me.on_version_upload(event, ctx),
            SessionEvent::Notify {
                account,
                notification,
            } => me.show_notification(account, notification, ctx),
            SessionEvent::BackgroundUnread => {
                me.update_app_badge(ctx);
                me.on_status_changed(ctx);
            }
            SessionEvent::NotificationClicked(target) => me.open_target(target.clone(), ctx),
            SessionEvent::OpenDialog(request) => me.open_interactive(request.clone(), ctx),
            SessionEvent::DialogSubmitted {
                callback_id,
                result,
            } => me.on_dialog_submitted(callback_id, result, ctx),
            SessionEvent::CommandDone {
                result: Ok(response),
                ..
            } if !response.goto_location.is_empty() => {
                let location = response.goto_location.clone();
                me.go_to_location(&location, ctx);
            }
            SessionEvent::Error(message) => me.show_error(message.clone(), ctx),
            SessionEvent::Changed(deltas) => {
                if deltas.iter().any(|delta| {
                    matches!(
                        delta,
                        StoreDelta::ChannelRemoved(_) | StoreDelta::PostsRemoved(_)
                    )
                }) {
                    me.drop_gone_tabs(ctx);
                    me.close_gone_thread(ctx);
                }
                if deltas.iter().any(affects_tabs) {
                    me.sync_tabs(ctx);
                }
                if deltas.iter().any(|delta| {
                    matches!(
                        delta,
                        StoreDelta::ThreadCountsChanged(_) | StoreDelta::CrtChanged
                    )
                }) {
                    me.update_activity_badge(ctx);
                }
                if deltas.iter().any(crate::session::affects_unread) {
                    me.update_app_badge(ctx);
                }
            }
            _ => {}
        });
        let login = ctx.add_typed_action_view(LoginView::new);
        let mut root = Self {
            login,
            workspace: None,
            chats: None,
            channel: None,
            thread: None,
            file_views: HashMap::new(),
            waiting_files: HashSet::new(),
            pane_views: Vec::new(),
            shown_panes: None,
            announced: None,
            split_direction: None,
            pane_focused_by_workspace: false,
            panel_file: None,
            lightbox: None,
            versions: HashMap::new(),
            edit_history: None,
            activity: None,
            channel_pane: None,
            history: None,
            files: None,
            search: None,
            interactive: None,
            schedule: None,
            picker: None,
            theme_creator: None,
            files_opening: HashMap::new(),
            switcher: None,
            switcher_open: false,
            settings: None,
            settings_shown: false,
            tabs: ChatTabs::new(DEFAULT_MAX_TABS),
            tabs_restored: false,
            open_channel: None,
            dialog: None,
            buttons: Buttons::default(),
            connection: None,
            retry_at: None,
            was_online: false,
            ticking: false,
            banner_action: None,
            errors: Vec::new(),
            errors_shown: 0,
            error_close: MouseStateHandle::default(),
            saved: None,
            saved_shown: 0,
            saved_folder: MouseStateHandle::default(),
            saved_close: MouseStateHandle::default(),
            window: ctx.window_id(),
            window_buttons: Default::default(),
            app_badge: Default::default(),
            zoom_wheel: Rc::default(),
        };
        ctx.subscribe_to_model(&ml_workspace::WindowFrame::handle(ctx), |_, _, _, ctx| {
            ctx.notify()
        });
        ml_workspace::window_controls::show_native_buttons(ctx, root.window);
        root.on_state_changed(ctx);
        root
    }

    fn on_state_changed(&mut self, ctx: &mut ViewContext<Self>) {
        // The Settings tab moves to the new workspace as it was.
        if let Some(workspace) = &self.workspace {
            self.settings_shown = workspace.as_ref(ctx).is_settings_shown();
        }
        let settings_shown = self.settings_shown;
        self.dialog = None;
        self.connection = None;
        self.retry_at = None;
        self.was_online = false;
        self.errors.clear();
        self.switcher_open = false;
        self.tabs = ChatTabs::new(max_tabs(ctx));
        self.tabs_restored = false;
        self.open_channel = None;
        self.panel_file = None;
        if Session::as_ref(ctx).active().is_some() {
            // A fresh workspace per sign-in: nothing of another account stays on screen.
            let workspace = ctx.add_typed_action_view(Workspace::new);
            ctx.subscribe_to_view(&workspace, |me, _, event, ctx| {
                me.on_workspace_event(event, ctx)
            });
            let switcher = ctx.add_typed_action_view(SwitcherView::new);
            ctx.subscribe_to_view(&switcher, |me, _, event, ctx| match event {
                SwitcherEvent::Chosen(channel) => {
                    me.close_switcher(ctx);
                    let key = ChatKey::Channel(channel.clone());
                    match me.split_direction.take() {
                        Some(direction) => me.split_with(key, direction, ctx),
                        None => me.open_key(key, ctx),
                    }
                }
                SwitcherEvent::Dismissed => {
                    me.split_direction = None;
                    me.close_switcher(ctx);
                }
            });
            self.switcher = Some(switcher);
            let chats = ctx.add_typed_action_view(ChatsView::new);
            ctx.subscribe_to_view(&chats, |me, _, event, ctx| me.on_chats_event(event, ctx));
            let pane = ViewPane(chats.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::Chats, Some(Box::new(pane)), ctx)
            });
            let channel = ctx.add_typed_action_view(ChannelView::new);
            ctx.subscribe_to_view(&channel, |me, view, event, ctx| {
                me.on_channel_view_event(view, event, ctx)
            });
            let content = ViewPane(channel.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_content(Some(Box::new(content)), ctx)
            });
            self.channel = Some(channel);
            self.pane_views.clear();
            self.shown_panes = None;
            let thread = ctx.add_typed_action_view(ChannelView::new_panel);
            ctx.subscribe_to_view(&thread, |me, view, event, ctx| {
                me.on_channel_view_event(view, event, ctx)
            });
            let panel = ViewPane(thread.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_right_panel(Some(Box::new(panel)), ctx)
            });
            self.thread = Some(thread);
            let edit_history = ctx.add_typed_action_view(EditHistoryView::new);
            ctx.subscribe_to_view(&edit_history, |me, _, event, ctx| match event {
                EditHistoryEvent::Close => {
                    me.close_thread(ctx);
                    me.focus_chat(ctx);
                }
                EditHistoryEvent::Restore {
                    post,
                    version,
                    message,
                } => {
                    me.open_dialog(
                        Dialog::RestoreVersion {
                            post: post.clone(),
                            version: version.clone(),
                            message: message.clone(),
                        },
                        ctx,
                    );
                    ctx.notify();
                }
            });
            self.edit_history = Some(edit_history);
            let channel_pane = ctx.add_typed_action_view(ChannelPane::new);
            ctx.subscribe_to_view(&channel_pane, |me, _, event, ctx| match event {
                ChannelPaneEvent::ShowPost(post) => me.show_post(post.clone(), ctx),
                ChannelPaneEvent::OpenFile(info) => {
                    let images =
                        if crate::file_cards::kind_of(info) == crate::file_cards::FileKind::Image {
                            vec![info.as_ref().clone()]
                        } else {
                            Vec::new()
                        };
                    me.open_from_files(info.as_ref().clone(), images, Then::Open, ctx)
                }
            });
            let pane = ViewPane(channel_pane.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::Channel, Some(Box::new(pane)), ctx)
            });
            self.channel_pane = Some(channel_pane);
            let activity = ctx.add_typed_action_view(ActivityPane::new);
            ctx.subscribe_to_view(&activity, |me, _, event, ctx| match event {
                ActivityEvent::Post(post) => me.open_post(post.clone(), ctx),
                ActivityEvent::Thread(root) => me.open_thread(root.clone(), true, ctx),
                ActivityEvent::Chat { channel, root } => {
                    if root.is_empty() {
                        me.open_chat(channel.clone(), ctx);
                    } else {
                        me.open_thread(root.clone(), true, ctx);
                    }
                }
            });
            let pane = ViewPane(activity.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::Activity, Some(Box::new(pane)), ctx)
            });
            self.activity = Some(activity);
            let history = ctx.add_typed_action_view(HistoryPane::new);
            ctx.subscribe_to_view(&history, |me, _, event, ctx| match event {
                HistoryEvent::ShowPost(post) => me.show_post(post.clone(), ctx),
                HistoryEvent::Matches(matches) => {
                    if let Some(view) = &me.focused_chat_view() {
                        let matches = matches.clone();
                        view.update(ctx, |view, ctx| view.set_search_matches(matches, ctx));
                    }
                }
                HistoryEvent::Filter(filter) => {
                    if let Some(view) = &me.focused_chat_view() {
                        let filter = filter.clone();
                        view.update(ctx, |view, ctx| view.set_filter(filter, ctx));
                    }
                }
            });
            let pane = ViewPane(history.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::History, Some(Box::new(pane)), ctx)
            });
            self.history = Some(history);
            let files = ctx.add_typed_action_view(FilesPane::new);
            ctx.subscribe_to_view(&files, |me, _, event, ctx| match event {
                FilesEvent::Open { info, images } => {
                    me.open_from_files(info.as_ref().clone(), images.clone(), Then::Open, ctx)
                }
                FilesEvent::OpenExternally(info) => {
                    me.open_from_files(info.as_ref().clone(), Vec::new(), Then::OpenWithApp, ctx)
                }
                FilesEvent::SaveAs(info) => {
                    me.open_from_files(info.as_ref().clone(), Vec::new(), Then::SaveAs, ctx)
                }
                FilesEvent::ShowPost { channel, post } => {
                    me.go_to_post(channel.clone(), post.clone(), ctx)
                }
                FilesEvent::OpenChat(channel) => me.open_chat(channel.clone(), ctx),
            });
            let pane = ViewPane(files.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::Files, Some(Box::new(pane)), ctx)
            });
            self.files = Some(files);
            let search = ctx.add_typed_action_view(SearchPane::new);
            ctx.subscribe_to_view(&search, |me, _, event, ctx| match event {
                SearchEvent::Post(post) => me.open_post(post.clone(), ctx),
                SearchEvent::OpenFile { info, images } => {
                    me.open_from_files(info.as_ref().clone(), images.clone(), Then::Open, ctx)
                }
                SearchEvent::SaveFile(info) => {
                    me.open_from_files(info.as_ref().clone(), Vec::new(), Then::SaveAs, ctx)
                }
                SearchEvent::ShowPost { channel, post } => {
                    me.go_to_post(channel.clone(), post.clone(), ctx)
                }
            });
            let pane = ViewPane(search.clone());
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_tool_pane(ToolPanelTab::Search, Some(Box::new(pane)), ctx)
            });
            self.search = Some(search);
            let team = chats.as_ref(ctx).team().cloned();
            if let Some(pane) = &self.channel_pane {
                let team = team.clone();
                pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
            }
            if let Some(pane) = &self.activity {
                let team = team.clone();
                pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
            }
            if let Some(pane) = &self.search {
                let team = team.clone();
                pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
            }
            AccountThemeFollower::handle(ctx)
                .update(ctx, |follower, ctx| follower.set_team(team, ctx));
            ctx.focus(&workspace);
            self.workspace = Some(workspace);
            self.chats = Some(chats);
            self.restore_tabs(ctx);
            self.on_status_changed(ctx);
            if let Some(settings) = self.settings.clone() {
                self.attach_settings(settings, settings_shown, ctx);
            }
        } else {
            self.workspace = None;
            self.chats = None;
            self.channel = None;
            self.pane_views.clear();
            self.shown_panes = None;
            self.split_direction = None;
            self.thread = None;
            self.edit_history = None;
            self.activity = None;
            self.channel_pane = None;
            self.history = None;
            self.files = None;
            self.search = None;
            self.files_opening.clear();
            self.switcher = None;
            ctx.focus(&self.login);
        }
        ctx.notify();
    }

    fn on_chats_event(&mut self, event: &ChatsEvent, ctx: &mut ViewContext<Self>) {
        match event {
            ChatsEvent::Open(channel) => self.open_chat(channel.clone(), ctx),
            ChatsEvent::TeamChanged(team) => {
                if let Some(pane) = &self.channel_pane {
                    let team = team.clone();
                    pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
                }
                if let Some(pane) = &self.activity {
                    let team = team.clone();
                    pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
                }
                if let Some(pane) = &self.search {
                    let team = team.clone();
                    pane.update(ctx, |pane, ctx| pane.set_team(team, ctx));
                }
                self.update_activity_badge(ctx);
                let team = team.clone();
                AccountThemeFollower::handle(ctx)
                    .update(ctx, |follower, ctx| follower.set_team(team, ctx));
            }
            ChatsEvent::Dismissed => {
                if let Some(workspace) = &self.workspace {
                    ctx.focus(workspace);
                }
            }
        }
    }

    /// Shows a post in its chat (or thread): from the cache, else the chat loads the posts
    /// around it.
    fn go_to_post(&mut self, channel: ChannelId, post: PostId, ctx: &mut ViewContext<Self>) {
        let known = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
            .is_some_and(|store| store.posts.contains_key(&post));
        if known {
            self.open_post(post, ctx);
        } else {
            self.open_chat(channel, ctx);
            self.show_post(post, ctx);
        }
    }

    /// Events of the chat tab's view and of the right panel's thread view.
    /// A chat's or thread's event; a menu's picker needs to know which view asked.
    fn on_channel_view_event(
        &mut self,
        view: ViewHandle<ChannelView>,
        event: &ChannelEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        if let ChannelEvent::ClosePane = event {
            if let Some(key) = view.as_ref(ctx).key().cloned() {
                self.close_pane_of(&key, ctx);
            }
            return;
        }
        // Only the focused pane's chat is the one being read (History's current row).
        if let ChannelEvent::TopPost(_) = event
            && self.focused_chat_view().map(|focused| focused.id()) != Some(view.id())
            && self.thread.as_ref().map(|thread| thread.id()) != Some(view.id())
        {
            return;
        }
        if let ChannelEvent::ChooseScheduleTime { channel, has_files } = event {
            self.open_schedule_dialog(view, channel.clone(), *has_files, ctx);
            return;
        }
        if let ChannelEvent::PickOption {
            post,
            action,
            cookie,
            name,
            data_source,
        } = event
        {
            self.open_picker(
                Picker {
                    view,
                    post: post.clone(),
                    action: action.clone(),
                    cookie: cookie.clone(),
                },
                name,
                data_source,
                ctx,
            );
        } else {
            self.on_channel_event(event, ctx);
        }
    }

    fn on_channel_event(&mut self, event: &ChannelEvent, ctx: &mut ViewContext<Self>) {
        match event {
            ChannelEvent::OpenChannel(channel) => self.open_chat(channel.clone(), ctx),
            ChannelEvent::GoToPost { channel, post } => {
                self.go_to_post(channel.clone(), post.clone(), ctx)
            }
            ChannelEvent::ConfirmDelete { post, replies } => {
                self.open_dialog(
                    Dialog::DeletePost {
                        post: post.clone(),
                        replies: *replies,
                    },
                    ctx,
                );
                ctx.notify();
            }
            ChannelEvent::OpenFile { path, info } => self.open_file(path.clone(), info, ctx),
            ChannelEvent::NewSnippet { channel, root } => {
                self.new_snippet(channel.clone(), root.clone(), ctx)
            }
            ChannelEvent::OpenAttachment(info) => {
                self.open_key(
                    ChatKey::File(FileTab {
                        id: info.id.clone(),
                        name: info.name.clone(),
                        channel: info.channel_id.clone(),
                        post: PostId::default(),
                        root: PostId::default(),
                        role: FileRole::Attachment,
                    }),
                    ctx,
                );
            }
            ChannelEvent::OpenImages { images, index } => {
                self.open_lightbox(images.clone(), *index, ctx)
            }
            ChannelEvent::ReactionLimit => {
                self.open_dialog(Dialog::ReactionLimit, ctx);
                ctx.notify();
            }
            ChannelEvent::SaveFailed(message) => self.show_error(message.clone(), ctx),
            ChannelEvent::ClearFilter => {
                if let Some(history) = &self.history {
                    history.update(ctx, |history, ctx| history.clear_filter(ctx));
                }
            }
            ChannelEvent::OpenThread(root) => self.open_thread(root.clone(), true, ctx),
            ChannelEvent::ShowEditHistory(post) => self.show_edit_history(post.clone(), ctx),
            ChannelEvent::OpenInTab(root) => {
                self.close_thread(ctx);
                self.open_key(ChatKey::Thread(root.clone()), ctx);
            }
            ChannelEvent::OpenBeside(root) => {
                self.close_thread(ctx);
                self.split_with(ChatKey::Thread(root.clone()), Direction::Right, ctx);
            }
            ChannelEvent::Close => {
                self.close_thread(ctx);
                self.focus_chat(ctx);
            }
            ChannelEvent::TopPost(post) => {
                if let Some(history) = &self.history {
                    let post = post.clone();
                    history.update(ctx, |history, ctx| history.set_current(post, false, ctx));
                }
            }
            ChannelEvent::SearchServer(terms) => {
                if let Some(workspace) = &self.workspace {
                    workspace.update(ctx, |workspace, ctx| {
                        workspace.open_tool_panel_tab(ToolPanelTab::Search, ctx)
                    });
                }
                if let Some(search) = &self.search {
                    let terms = terms.clone();
                    search.update(ctx, |search, ctx| search.search_for(&terms, ctx));
                }
            }
            ChannelEvent::LeaveChat(channel) => self.leave_chat(channel.clone(), ctx),
            ChannelEvent::SeeScheduled => {
                if let Some(workspace) = &self.workspace {
                    workspace.update(ctx, |workspace, ctx| {
                        workspace.open_tool_panel_tab(ToolPanelTab::Activity, ctx)
                    });
                }
                if let Some(activity) = &self.activity {
                    activity.update(ctx, |activity, ctx| {
                        activity.show(crate::activity_pane::Section::Scheduled, ctx)
                    });
                }
            }
            // Handled with its view in `on_channel_view_event`.
            ChannelEvent::PickOption { .. }
            | ChannelEvent::ChooseScheduleTime { .. }
            | ChannelEvent::ClosePane => {}
            ChannelEvent::Logout => {
                self.open_dialog(Dialog::Account, ctx);
                ctx.notify();
            }
            ChannelEvent::SearchHistory(term) => {
                if let Some(workspace) = &self.workspace {
                    workspace.update(ctx, |workspace, ctx| {
                        workspace.open_tool_panel_tab(ToolPanelTab::History, ctx)
                    });
                }
                if let Some(history) = &self.history {
                    let term = term.clone();
                    history.update(ctx, |history, ctx| history.search_for(term, ctx));
                }
            }
            ChannelEvent::OpenHistory(post) => {
                if let Some(workspace) = &self.workspace {
                    workspace.update(ctx, |workspace, ctx| {
                        workspace.open_tool_panel_tab(ToolPanelTab::History, ctx)
                    });
                }
                if let Some(history) = &self.history {
                    let post = post.clone();
                    history.update(ctx, |history, ctx| history.set_current(post, true, ctx));
                }
            }
        }
    }

    /// A downloaded file the user opened (§14.2): text, code, Markdown and notebooks in a file
    /// tab; anything else with the system's app.
    fn open_file(
        &mut self,
        path: std::path::PathBuf,
        info: &mm_model::FileInfo,
        ctx: &mut ViewContext<Self>,
    ) {
        let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        if ml_file_views::file_view_kind(&path, size).is_text() {
            let file = FileTab {
                id: info.id.clone(),
                name: info.name.clone(),
                channel: info.channel_id.clone(),
                post: info.post_id.clone(),
                root: PostId::default(),
                role: FileRole::Posted,
            };
            // A file with a tab or pane shows there; else where `files.open_in` says.
            let key = ChatKey::File(file.clone());
            let open_in = *ChatSettings::as_ref(ctx).open_files_in.value();
            match open_in {
                _ if self.tabs.position(&key).is_some() => self.open_key(key, ctx),
                OpenFilesIn::RightPanel => self.show_file_in_panel(file, true, ctx),
                // Beside the chat it came from, when that is the one shown.
                OpenFilesIn::SplitPane
                    if self
                        .tabs
                        .active_key()
                        .is_some_and(|active| active.is_chat()) =>
                {
                    self.split_with(key, Direction::Right, ctx)
                }
                OpenFilesIn::SplitPane | OpenFilesIn::NewTab => self.open_key(key, ctx),
            }
        } else {
            self.open_externally(path, ctx);
        }
    }

    /// Shows the chat's images over the window, from `index`, downloading the one shown.
    fn open_lightbox(
        &mut self,
        images: Vec<mm_model::FileInfo>,
        index: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        if images.is_empty() {
            return;
        }
        let index = index.min(images.len() - 1);
        Session::as_ref(ctx).send(Command::OpenFile(Box::new(images[index].clone())));
        self.lightbox = Some(Lightbox {
            images,
            index,
            component: ui_components::lightbox::Lightbox::default(),
        });
        // The keys (Esc, ←, →) go to the lightbox.
        ctx.focus_self();
        ctx.notify();
    }

    fn step_image(&mut self, delta: isize, ctx: &mut ViewContext<Self>) {
        let Some(lightbox) = &mut self.lightbox else {
            return;
        };
        let next = lightbox.index as isize + delta;
        if next < 0 || next as usize >= lightbox.images.len() {
            return;
        }
        lightbox.index = next as usize;
        let info = lightbox.images[lightbox.index].clone();
        Session::as_ref(ctx).send(Command::OpenFile(Box::new(info)));
        ctx.notify();
    }

    fn render_lightbox(&self, lightbox: &Lightbox, app: &AppContext) -> Box<dyn Element> {
        use ui_components::lightbox::{LightboxImage, LightboxImageSource, NavigationDirection};
        let dir = Session::as_ref(app)
            .active()
            .map(|active| active.account_dir().to_owned())
            .unwrap_or_default();
        let count = lightbox.images.len();
        let images: Vec<LightboxImage> = lightbox
            .images
            .iter()
            .enumerate()
            .map(|(index, info)| {
                // Only the image shown needs its source: the file, else its preview.
                let path = (index == lightbox.index)
                    .then(|| {
                        let file = mm_sync::files::file_path(&dir, info);
                        if file.is_file() {
                            Some(file)
                        } else {
                            crate::file_cards::CardFiles::image_on_disk(&dir, &info.id)
                        }
                    })
                    .flatten();
                LightboxImage {
                    source: match path {
                        Some(path) => LightboxImageSource::Resolved {
                            asset_source: warpui::assets::asset_cache::AssetSource::LocalFile {
                                path: path.to_string_lossy().into_owned(),
                                content_version: None,
                            },
                        },
                        None => LightboxImageSource::Loading,
                    },
                    description: Some(format!(
                        "{} · {} · {} of {count}",
                        info.name,
                        crate::file_cards::human_size(info.size),
                        index + 1
                    )),
                }
            })
            .collect();
        let current = &lightbox.images[lightbox.index];
        let native = if current.width > 0 && current.height > 0 {
            pathfinder_geometry::vector::vec2f(current.width as f32, current.height as f32)
        } else {
            pathfinder_geometry::vector::vec2f(1600., 1200.)
        };
        let appearance = Appearance::as_ref(app);
        lightbox.component.render(
            appearance,
            ui_components::lightbox::Params {
                images: &images,
                current_index: lightbox.index,
                on_dismiss: std::sync::Arc::new(|ctx, _| {
                    ctx.dispatch_typed_action(RootAction::CloseLightbox)
                }),
                current_image_native_size: Some(native),
                options: ui_components::lightbox::Options {
                    dismiss_keystroke: warpui::keymap::Keystroke::parse("escape").ok(),
                    on_navigate: Some(std::sync::Arc::new(|direction, ctx, _| {
                        ctx.dispatch_typed_action(RootAction::StepImage(match direction {
                            NavigationDirection::Previous => -1,
                            NavigationDirection::Next => 1,
                        }))
                    })),
                },
            },
        )
    }

    /// "New snippet" (§14.2): an empty text file in the account's snippets folder, open for
    /// writing in a tab of its own; "Attach to message" puts it in the chat's composer.
    fn new_snippet(&mut self, channel: ChannelId, root: PostId, ctx: &mut ViewContext<Self>) {
        let Some(dir) = Session::as_ref(ctx)
            .active()
            .map(|active| active.account_dir().to_owned())
        else {
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        let taken = self.names_taken(&channel, &root, None, ctx);
        let name = crate::attachments::unique_name("snippet.txt", &taken);
        let path = dir.join("snippets").join(stamp.to_string()).join(&name);
        let created = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, ""));
        if let Err(error) = created {
            self.show_error(format!("Couldn't create the snippet: {error}"), ctx);
            return;
        }
        self.open_key(
            ChatKey::File(FileTab {
                id: format!("snippet-{stamp}").into(),
                name,
                channel,
                post: PostId::default(),
                root,
                role: FileRole::Snippet(path),
            }),
            ctx,
        );
    }

    /// The names a new text file of a message (a chat's, or a thread's: `root`) can't take: the
    /// files attached to it in a composer, and the other new text files open for it (but
    /// `except`).
    fn names_taken(
        &self,
        channel: &ChannelId,
        root: &PostId,
        except: Option<&mm_model::FileId>,
        ctx: &ViewContext<Self>,
    ) -> Vec<String> {
        // every chat view's composer keeps the attachments of the chats it showed
        let views = self
            .channel
            .iter()
            .chain(self.thread.iter())
            .chain(self.pane_views.iter());
        let mut taken: Vec<String> = views
            .flat_map(|view| view.as_ref(ctx).attachment_names(channel, root, ctx))
            .collect();
        let files = self.tabs.all_keys();
        let open = files
            .iter()
            .filter_map(ChatKey::file)
            .chain(self.panel_file.iter())
            .filter(|file| matches!(file.role, FileRole::Snippet(_)))
            .filter(|file| file.channel == *channel && file.root == *root)
            .filter(|file| Some(&file.id) != except);
        taken.extend(open.map(|file| file.name.clone()));
        taken
    }

    /// A new text file's name from its header (ReportedIssues.md COMP-005): refused when
    /// another file of its message has it; else the file on disk and its tab take it.
    fn rename_snippet(&mut self, file: &FileTab, name: &str, ctx: &mut ViewContext<Self>) {
        let FileRole::Snippet(path) = &file.role else {
            return;
        };
        let Some(view) = self.file_views.get(&file.id).cloned() else {
            return;
        };
        let taken = self.names_taken(&file.channel, &file.root, Some(&file.id), ctx);
        let result = if crate::attachments::is_taken(name, &taken) {
            Err(format!("Another file of this message is named {name}."))
        } else {
            let renamed = path.with_file_name(name);
            std::fs::rename(path, &renamed)
                .map(|()| renamed)
                .map_err(|error| format!("Couldn't rename the file: {error}"))
        };
        if let Ok(renamed) = &result {
            let renamed = FileTab {
                name: name.to_owned(),
                role: FileRole::Snippet(renamed.clone()),
                ..file.clone()
            };
            self.tabs
                .replace_key(&ChatKey::File(file.clone()), ChatKey::File(renamed.clone()));
            if self.panel_file.as_ref() == Some(file) {
                self.panel_file = Some(renamed);
            }
            self.after_tabs_change(ctx);
        }
        view.update(ctx, |view, ctx| view.renamed(result, ctx));
    }

    /// The file's tab as it is now (a rename changes it), or `file` as it was opened.
    fn current_file_tab(&self, file: &FileTab) -> FileTab {
        self.panel_file
            .iter()
            .cloned()
            .chain(
                self.tabs
                    .all_keys()
                    .into_iter()
                    .filter_map(|key| key.file().cloned()),
            )
            .find(|open| open.id == file.id)
            .unwrap_or_else(|| file.clone())
    }

    /// Shows the composer a new text file goes to and runs `update` on its view: its chat's,
    /// or its thread's (the thread's tab, or else the right panel).
    fn with_composer(
        &mut self,
        file: &FileTab,
        ctx: &mut ViewContext<Self>,
        update: impl FnOnce(&mut ChannelView, &mut ViewContext<ChannelView>),
    ) {
        if file.root.is_empty() {
            self.with_chat(file, ctx, update);
            return;
        }
        let key = ChatKey::Thread(file.root.clone());
        let view = if self.tabs.position(&key).is_some() {
            self.open_key(key, ctx);
            self.focused_chat_view()
        } else {
            self.open_thread(file.root.clone(), true, ctx);
            self.thread.clone()
        };
        if let Some(view) = view {
            view.update(ctx, update);
        }
    }

    /// Shows the file's chat and runs `update` on its view (to reach its composer).
    fn with_chat(
        &mut self,
        file: &FileTab,
        ctx: &mut ViewContext<Self>,
        update: impl FnOnce(&mut ChannelView, &mut ViewContext<ChannelView>),
    ) {
        self.open_chat(file.channel.clone(), ctx);
        if let Some(view) = self.focused_chat_view() {
            view.update(ctx, update);
        }
    }

    /// Closes a tab; the next one shown is the file's chat or the most recently used tab.
    fn close_tab(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let store = Session::as_ref(ctx).store().cloned();
        let store = store.as_ref().and_then(|store| store.read().ok());
        self.tabs.close(index, |key| {
            store.as_deref().and_then(|store| key_channel(store, key))
        });
    }

    /// Closes a file's tab without asking (its edits went somewhere).
    fn close_file_tab(&mut self, file: &FileTab, ctx: &mut ViewContext<Self>) {
        if let Some(view) = self.file_views.get(&file.id).cloned() {
            view.update(ctx, |view, ctx| view.mark_saved(ctx));
        }
        let key = ChatKey::File(file.clone());
        if let Some(index) = self.tabs.position(&key) {
            if self.tabs.tabs()[index].panes.is_some() {
                self.tabs.focus_pane(index, &key);
                self.tabs.close_pane(index);
            } else {
                self.close_tab(index, ctx);
            }
            self.after_tabs_change(ctx);
        }
    }

    /// A file was edited (its tab is pinned, so the tab limit never closes it), or its edits
    /// were sent, saved or discarded: the tab's mark changes.
    fn on_file_edited(&mut self, file: &FileTab, ctx: &mut ViewContext<Self>) {
        let edited = self
            .file_views
            .get(&file.id)
            .is_some_and(|view| view.as_ref(ctx).is_edited(ctx));
        let key = ChatKey::File(file.clone());
        if edited
            && let Some(index) = self.tabs.position(&key)
            && !self.tabs.tabs()[index].pinned
        {
            self.tabs.toggle_pin(index);
            self.after_tabs_change(ctx);
        }
        self.sync_tabs(ctx);
    }

    /// "Send as new version" (§14.2): the edited text is uploaded and posted as a reply in
    /// the thread of the file's message.
    fn send_new_version(
        &mut self,
        file: &FileTab,
        name: String,
        text: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let client_id = format!(
            "version-{}-{}",
            file.id,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |time| time.as_millis())
        );
        self.versions.insert(client_id.clone(), file.clone());
        Session::as_ref(ctx).send(Command::UploadFile {
            channel: file.channel.clone(),
            client_id,
            name,
            source: mm_sync::UploadSource::Bytes(text.into_bytes()),
        });
    }

    fn on_version_upload(
        &mut self,
        event: &crate::session::UploadEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        use crate::session::UploadEvent;
        match event {
            UploadEvent::Progress { .. } => {}
            UploadEvent::Done { client_id, info } => {
                let Some(file) = self.versions.remove(client_id) else {
                    return;
                };
                // A reply in the thread of the file's message (its root, or itself).
                let root = Session::as_ref(ctx)
                    .store()
                    .and_then(|store| store.read().ok())
                    .and_then(|store| store.posts.get(&file.post).map(|post| post.root_id.clone()))
                    .filter(|root| !root.is_empty())
                    .unwrap_or_else(|| file.post.clone());
                Session::as_ref(ctx).send(Command::SendPost {
                    channel: file.channel.clone(),
                    root,
                    message: format!("Updated `{}`", info.name),
                    files: vec![info.as_ref().clone()],
                });
                if let Some(view) = self.file_views.get(&file.id).cloned() {
                    view.update(ctx, |view, ctx| view.mark_saved(ctx));
                }
            }
            UploadEvent::Failed { client_id, error } => {
                if let Some(file) = self.versions.remove(client_id) {
                    self.show_error(
                        format!("The new version of {} wasn't sent: {error}", file.name),
                        ctx,
                    );
                }
            }
        }
    }

    /// A file tab waiting for its download gets a new view.
    fn reload_file_tab(&mut self, id: &mm_model::FileId, ctx: &mut ViewContext<Self>) {
        if !self.waiting_files.remove(id) {
            return;
        }
        if self.file_views.remove(id).is_some() {
            // The panes are set again with the new view.
            self.shown_panes = None;
            if let Some(file) = self.panel_file.clone().filter(|file| file.id == *id) {
                self.show_file_in_panel(file, false, ctx);
            }
            self.show_tab_content(ctx);
        }
    }

    /// The system's app opens the file, after a confirmation for programs and scripts (§14.3).
    /// A file from the Files tab: an image opens in the lightbox with its chat's images;
    /// other files are opened, opened with the system's app or saved elsewhere, at once when
    /// on disk, else after their download.
    fn open_from_files(
        &mut self,
        info: mm_model::FileInfo,
        images: Vec<mm_model::FileInfo>,
        then: Then,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(index) = images.iter().position(|image| image.id == info.id) {
            self.open_lightbox(images, index, ctx);
            return;
        }
        let Some(dir) = Session::as_ref(ctx)
            .active()
            .map(|active| active.account_dir().to_owned())
        else {
            return;
        };
        let path = mm_sync::files::file_path(&dir, &info);
        if path.is_file() {
            self.then(path, &info, then, ctx);
            return;
        }
        self.files_opening
            .insert(info.id.clone(), (info.clone(), then));
        Session::as_ref(ctx).send(Command::OpenFile(Box::new(info)));
    }

    fn then(
        &mut self,
        path: std::path::PathBuf,
        info: &mm_model::FileInfo,
        then: Then,
        ctx: &mut ViewContext<Self>,
    ) {
        match then {
            Then::Open => self.open_file(path, info, ctx),
            Then::OpenWithApp => self.open_externally(path, ctx),
            Then::SaveAs => {
                if let Some(folder) = ml_file_views::download::download_folder(ctx) {
                    match ml_file_views::download::copy_into(&folder, &info.name, &path) {
                        Ok(saved) => self.show_saved(saved, ctx),
                        Err(error) => self.show_error(
                            format!(
                                "Couldn't save {} in {}: {error}",
                                info.name,
                                folder.display()
                            ),
                            ctx,
                        ),
                    }
                    return;
                }
                let config = warpui::platform::file_picker::SaveFilePickerConfiguration::new()
                    .with_default_filename(info.name.clone());
                ctx.open_save_file_picker(
                    move |target, me, ctx| {
                        let Some(target) = target else {
                            return;
                        };
                        if let Err(error) = std::fs::copy(&path, &target) {
                            me.show_error(format!("Couldn't save the file: {error}"), ctx);
                        }
                    },
                    config,
                );
            }
        }
    }

    /// A file asked for from the Files tab is downloaded: open it.
    fn open_requested(
        &mut self,
        id: &mm_model::FileId,
        path: &std::path::Path,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some((info, then)) = self.files_opening.remove(id) {
            self.then(path.to_owned(), &info, then, ctx);
        }
    }

    fn open_externally(&mut self, path: std::path::PathBuf, ctx: &mut ViewContext<Self>) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if crate::file_cards::is_executable(&name) {
            self.open_dialog(Dialog::OpenExecutable(path), ctx);
            ctx.notify();
        } else {
            ctx.open_file_path(&path);
        }
    }

    /// The workspace shows the active file tab's view, else the chat view.
    /// Shows the active tab: its view, or its split panes (M9 step 9), each chat pane in a
    /// chat view of its own and each file in its file view.
    fn show_tab_content(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let all = self.tabs.all_keys();
        let open: HashSet<mm_model::FileId> = all
            .iter()
            .filter_map(|key| key.file().map(|file| file.id.clone()))
            .collect();
        let panel = self.panel_file.as_ref().map(|file| &file.id);
        self.file_views
            .retain(|id, _| open.contains(id) || panel == Some(id));
        self.waiting_files
            .retain(|id| open.contains(id) || panel == Some(id));
        // The chat views forget the chats no tab shows.
        for view in self.chat_views() {
            view.update(ctx, |view, _| view.retain(&all));
        }
        let Some(tab) = self
            .tabs
            .active()
            .and_then(|index| self.tabs.tabs().get(index))
            .cloned()
        else {
            return;
        };
        let layout = tab.layout();
        let shown = (layout.clone(), tab.key.clone());
        if self.shown_panes.as_ref() == Some(&shown) {
            return;
        }
        self.shown_panes = Some(shown);
        let split = layout.is_split();
        let keys: Vec<ChatKey> = layout.leaves().into_iter().cloned().collect();
        let chats: Vec<ChatKey> = keys.iter().filter(|key| key.is_chat()).cloned().collect();
        // The chat views showing something else let it go first, so their composers save
        // drafts before another view opens the same chat. Without a chat pane the first view
        // keeps its chat, as it did for file tabs.
        let views = self.chat_views();
        for (slot, view) in views.iter().enumerate() {
            let wanted = chats.get(slot);
            if (wanted.is_some() || slot > 0) && view.as_ref(ctx).key() != wanted {
                view.update(ctx, |view, ctx| view.set_key(None, ctx));
            }
        }
        let mut panes: Vec<Box<dyn ml_workspace::ToolPane>> = Vec::with_capacity(keys.len());
        let mut slot = 0;
        for key in &keys {
            match key {
                ChatKey::File(file) => {
                    let view = self.file_view(file, ctx);
                    view.update(ctx, |view, ctx| view.set_in_panel(split, ctx));
                    panes.push(Box::new(ViewPane(view)));
                }
                ChatKey::Channel(_) | ChatKey::Thread(_) => {
                    let Some(view) = self.chat_view(slot, ctx) else {
                        return;
                    };
                    slot += 1;
                    let key = key.clone();
                    view.update(ctx, |view, ctx| {
                        view.set_in_split(split, ctx);
                        view.set_key(Some(key), ctx);
                    });
                    panes.push(Box::new(ViewPane(view)));
                }
            }
        }
        let focused = keys.iter().position(|key| *key == tab.key).unwrap_or(0);
        let mut next = 0;
        let indices = layout.map(&mut |_| {
            next += 1;
            next - 1
        });
        let focus = !std::mem::take(&mut self.pane_focused_by_workspace);
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_panes(indices, panes, focused, ctx);
            if focus {
                workspace.focus_content(ctx);
            }
        });
        self.announce_shown(&tab.key, keys.len() > 1, ctx);
    }

    /// Shows a dialog, and reads its title out to screen readers (M9 step 10c).
    fn open_dialog(&mut self, dialog: Dialog, ctx: &mut ViewContext<Self>) {
        let title = match &dialog {
            Dialog::Account => "Account",
            Dialog::DeletePost { .. } => "Delete message",
            Dialog::ReactionLimit => "You've reached the reaction limit",
            Dialog::OpenExecutable(_) => "Open this file?",
            Dialog::DiscardEdits { .. } => "Discard your changes?",
            Dialog::DeleteTheme(_) => "Are you sure you want to delete this theme?",
            Dialog::RestoreVersion { .. } => "Restore this version?",
        };
        crate::a11y::announce(ctx, format!("{title}, dialog. Escape closes it."));
        self.dialog = Some(dialog);
        // The keys go to the dialog (Escape closes it), not to a field behind it; closing it
        // gives the focus back (`focus_after_dialog`).
        ctx.focus_self();
    }

    /// Reads out the chat, thread or file now shown (or focused in a split), once each time it
    /// changes.
    fn announce_shown(&mut self, key: &ChatKey, split: bool, ctx: &mut ViewContext<Self>) {
        if self.announced.as_ref() == Some(key) || !crate::a11y::listening(ctx) {
            self.announced = Some(key.clone());
            return;
        }
        self.announced = Some(key.clone());
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let text = {
            let Ok(store) = store.read() else {
                return;
            };
            let what = match key {
                ChatKey::Channel(channel) => crate::a11y::chat(&store, channel),
                ChatKey::Thread(root) => {
                    let author = store
                        .posts
                        .get(root)
                        .and_then(|post| store.user_name(&post.user_id))
                        .unwrap_or_else(|| "someone".to_owned());
                    format!("Thread started by {author}")
                }
                ChatKey::File(file) => format!("File {}", file.name),
            };
            if split { format!("{what}, pane") } else { what }
        };
        crate::a11y::announce(ctx, text);
    }

    /// The chat views: the first pane's, then the further panes'.
    fn chat_views(&self) -> Vec<ViewHandle<ChannelView>> {
        self.channel
            .iter()
            .chain(&self.pane_views)
            .cloned()
            .collect()
    }

    /// The chat view of the active tab's `slot`th chat pane, made when first needed.
    fn chat_view(
        &mut self,
        slot: usize,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ViewHandle<ChannelView>> {
        if slot == 0 {
            return self.channel.clone();
        }
        while self.pane_views.len() < slot {
            let view = ctx.add_typed_action_view(ChannelView::new);
            ctx.subscribe_to_view(&view, |me, view, event, ctx| {
                me.on_channel_view_event(view, event, ctx)
            });
            self.pane_views.push(view);
        }
        self.pane_views.get(slot - 1).cloned()
    }

    /// The chat view of the focused pane, when it shows a chat or a thread.
    fn focused_chat_view(&self) -> Option<ViewHandle<ChannelView>> {
        let (layout, focused) = self.shown_panes.as_ref()?;
        let slot = layout
            .leaves()
            .into_iter()
            .filter(|key| key.is_chat())
            .position(|key| key == focused)?;
        match slot {
            0 => self.channel.clone(),
            slot => self.pane_views.get(slot - 1).cloned(),
        }
    }

    /// Splits the active tab's focused pane, the new pane showing `key` (M9 step 9); without
    /// a tab, `key` opens in one.
    fn split_with(&mut self, key: ChatKey, direction: Direction, ctx: &mut ViewContext<Self>) {
        let Some(index) = self.tabs.active() else {
            self.open_key(key, ctx);
            return;
        };
        self.tabs.split(index, key, direction);
        self.after_tabs_change(ctx);
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| workspace.show_chat_content(ctx));
        }
        self.focus_chat(ctx);
    }

    /// Esc in a file (ReportedIssues.md FILE-001): the right panel closes, or else the file's
    /// pane or tab; a file with edits not sent or saved asks first.
    fn close_file(&mut self, file: &FileTab, ctx: &mut ViewContext<Self>) {
        if self.panel_file.as_ref() != Some(file) {
            self.close_pane_of(&ChatKey::File(file.clone()), ctx);
            return;
        }
        if self.is_edited(file, ctx) {
            self.open_dialog(
                Dialog::DiscardEdits {
                    file: file.id.clone(),
                    name: file.name.clone(),
                    tab: false,
                },
                ctx,
            );
            ctx.notify();
            return;
        }
        self.close_thread(ctx);
        self.focus_chat(ctx);
    }

    /// Closes the pane showing `key` (its close button), asking first for a file with
    /// unsent edits; the tab itself when it isn't split.
    fn close_pane_of(&mut self, key: &ChatKey, ctx: &mut ViewContext<Self>) {
        let Some(index) = self.tabs.position(key) else {
            return;
        };
        self.tabs.focus_pane(index, key);
        self.after_tabs_change(ctx);
        self.close_focused_pane(ctx);
    }

    /// Ctrl/Cmd+Shift+W: closes the active tab's focused pane, or the tab when it isn't
    /// split. A file with unsent edits asks first.
    fn close_focused_pane(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(index) = self.tabs.active() else {
            return;
        };
        let tab = &self.tabs.tabs()[index];
        if tab.panes.is_none() {
            self.on_workspace_event(&WorkspaceEvent::CloseTab(index), ctx);
            return;
        }
        if let Some(file) = tab
            .key
            .file()
            .filter(|file| self.is_edited(file, ctx))
            .cloned()
        {
            self.open_dialog(
                Dialog::DiscardEdits {
                    file: file.id,
                    name: file.name,
                    tab: false,
                },
                ctx,
            );
            ctx.notify();
            return;
        }
        self.tabs.close_pane(index);
        self.after_tabs_change(ctx);
        self.focus_chat(ctx);
    }

    /// Whether a file's view has edits not sent or saved.
    fn is_edited(&self, file: &FileTab, ctx: &ViewContext<Self>) -> bool {
        self.file_views
            .get(&file.id)
            .is_some_and(|view| view.as_ref(ctx).is_edited(ctx))
    }

    /// Saves the open tabs for the account (once they were restored).
    fn save_tabs(&mut self, ctx: &mut ViewContext<Self>) {
        if self.tabs_restored {
            let json = self.tabs.to_json();
            Session::handle(ctx)
                .update(ctx, |session, _| session.set_ui_state(TABS_KEY, Some(json)));
        }
    }

    /// A file tab's view: the file, or "Downloading…" while it is fetched again (a tab
    /// restored after its bytes were evicted).
    fn file_view(
        &mut self,
        file: &FileTab,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<ml_file_views::FileView> {
        if let Some(view) = self.file_views.get(&file.id) {
            return view.clone();
        }
        let dir = Session::as_ref(ctx)
            .active()
            .map(|active| active.account_dir().to_owned())
            .unwrap_or_default();
        let path = match &file.role {
            FileRole::Snippet(path) => path.clone(),
            FileRole::Posted | FileRole::Attachment => {
                mm_sync::files::file_dir(&dir, &file.id).join(mm_sync::files::sanitize(&file.name))
            }
        };
        // A snippet whose file went (cleared data) starts empty again.
        if matches!(file.role, FileRole::Snippet(_)) && !path.is_file() {
            let _ = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, ""));
        }
        let view = if path.is_file() {
            ctx.add_typed_action_view(|ctx| ml_file_views::FileView::new(path, ctx))
        } else {
            self.waiting_files.insert(file.id.clone());
            Session::as_ref(ctx).send(Command::OpenFile(Box::new(mm_model::FileInfo {
                id: file.id.clone(),
                name: file.name.clone(),
                channel_id: file.channel.clone(),
                post_id: file.post.clone(),
                ..mm_model::FileInfo::default()
            })));
            ctx.add_typed_action_view(|ctx| {
                ml_file_views::FileView::waiting(path, "Downloading…".to_owned(), ctx)
            })
        };
        let opened = file.clone();
        ctx.subscribe_to_view(&view, move |me, _, event, ctx| {
            let tab = me.current_file_tab(&opened);
            me.on_file_view_event(&tab, event, ctx);
        });
        let (label, tooltip) = match &file.role {
            FileRole::Posted => (
                "Send as new version",
                "Upload the edited file and post it in reply to its message",
            ),
            FileRole::Snippet(_) => (
                "Attach to message",
                "Attach the file to the message you're writing",
            ),
            FileRole::Attachment => (
                "Replace attachment",
                "Put the edited file in place of the attachment",
            ),
        };
        let send = ml_file_views::view::SendButton {
            label: label.to_owned(),
            tooltip: tooltip.to_owned(),
        };
        let snippet = matches!(file.role, FileRole::Snippet(_));
        view.update(ctx, |view, ctx| {
            view.set_send_button(Some(send), ctx);
            if snippet {
                view.set_renamable(true, ctx);
                view.edit_now(ctx);
            }
        });
        self.file_views.insert(file.id.clone(), view.clone());
        view
    }

    /// What a file's view asks of the host; `tab` is the file as it is now.
    fn on_file_view_event(
        &mut self,
        tab: &FileTab,
        event: &ml_file_views::FileViewEvent,
        ctx: &mut ViewContext<Self>,
    ) {
        match event {
            ml_file_views::FileViewEvent::OpenExternally(path) => {
                self.open_externally(path.clone(), ctx)
            }
            ml_file_views::FileViewEvent::OpenLink(url) => ctx.open_url(url),
            ml_file_views::FileViewEvent::SendNewVersion { name, text } => match &tab.role {
                FileRole::Posted => self.send_new_version(tab, name.clone(), text.clone(), ctx),
                FileRole::Snippet(path) => {
                    let path = path.clone();
                    // the composer it was made from (ReportedIssues.md COMP-005)
                    self.with_composer(tab, ctx, |view, ctx| {
                        view.attach_text(name.clone(), text.clone(), ctx)
                    });
                    self.close_file_tab(tab, ctx);
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
                FileRole::Attachment => {
                    let id = tab.id.clone();
                    self.with_chat(tab, ctx, |view, ctx| {
                        view.replace_attachment(&id, name.clone(), text.clone(), ctx)
                    });
                    self.close_file_tab(tab, ctx);
                }
            },
            ml_file_views::FileViewEvent::EditedChanged => self.on_file_edited(tab, ctx),
            ml_file_views::FileViewEvent::OpenInTab => {
                if self.panel_file.as_ref() == Some(tab) {
                    // The tab takes the view as it is (edits included), then the panel closes.
                    self.open_key(ChatKey::File(tab.clone()), ctx);
                    self.close_thread(ctx);
                } else {
                    // A split pane's: the file moves to a tab of its own (M9 step 9).
                    let key = ChatKey::File(tab.clone());
                    if let Some(index) = self.tabs.position(&key)
                        && self.tabs.move_pane_out(index, &key)
                    {
                        self.after_tabs_change(ctx);
                        self.focus_chat(ctx);
                    }
                }
            }
            ml_file_views::FileViewEvent::ClosePanel => {
                if self.panel_file.as_ref() == Some(tab) {
                    self.close_thread(ctx);
                    self.focus_chat(ctx);
                } else {
                    self.close_pane_of(&ChatKey::File(tab.clone()), ctx);
                }
            }
            ml_file_views::FileViewEvent::Close => self.close_file(tab, ctx),
            ml_file_views::FileViewEvent::Rename(name) => self.rename_snippet(tab, name, ctx),
            ml_file_views::FileViewEvent::Saved(path) => self.show_saved(path.clone(), ctx),
            ml_file_views::FileViewEvent::SaveFailed(error) => self.show_error(error.clone(), ctx),
        }
    }

    /// Shows a thread in the right panel (`focus`: with the keyboard in its composer), or
    /// focuses its tab if it has one.
    fn open_thread(&mut self, root: mm_model::PostId, focus: bool, ctx: &mut ViewContext<Self>) {
        let key = ChatKey::Thread(root.clone());
        if self.tabs.position(&key).is_some() {
            if focus {
                self.open_key(key, ctx);
            }
            return;
        }
        let (Some(thread), Some(workspace)) = (self.thread.clone(), self.workspace.clone()) else {
            return;
        };
        self.show_thread_pane(ctx);
        thread.update(ctx, |thread, ctx| thread.set_thread(Some(root), ctx));
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_right_panel_open(true, ctx)
        });
        if focus {
            ctx.focus(&thread);
        }
        self.save_panel(ctx);
    }

    /// Shows a post's edit history in the right panel, in place of its thread.
    fn show_edit_history(&mut self, post: mm_model::PostId, ctx: &mut ViewContext<Self>) {
        let (Some(history), Some(workspace)) = (self.edit_history.clone(), self.workspace.clone())
        else {
            return;
        };
        self.release_panel_file(ctx);
        if let Some(thread) = &self.thread {
            thread.update(ctx, |thread, ctx| thread.set_thread(None, ctx));
        }
        let pane = ViewPane(history.clone());
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_right_panel(Some(Box::new(pane)), ctx);
            workspace.set_right_panel_open(true, ctx);
        });
        history.update(ctx, |history, ctx| history.show(Some(post), ctx));
        ctx.focus(&history);
        self.save_panel(ctx);
    }

    /// The right panel shows the thread view again (not the edit history or a file).
    fn show_thread_pane(&mut self, ctx: &mut ViewContext<Self>) {
        self.release_panel_file(ctx);
        let (Some(thread), Some(history), Some(workspace)) = (
            self.thread.clone(),
            self.edit_history.clone(),
            self.workspace.clone(),
        ) else {
            return;
        };
        if history.as_ref(ctx).post().is_none() {
            return;
        }
        history.update(ctx, |history, ctx| history.show(None, ctx));
        let pane = ViewPane(thread);
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_right_panel(Some(Box::new(pane)), ctx)
        });
    }

    /// Shows a file in the right panel instead of its thread or edit history (`focus`: with
    /// the keyboard in it).
    fn show_file_in_panel(&mut self, file: FileTab, focus: bool, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        if self.panel_file.as_ref() != Some(&file) {
            self.show_thread_pane(ctx);
        }
        if let Some(thread) = &self.thread {
            thread.update(ctx, |thread, ctx| thread.set_thread(None, ctx));
        }
        self.panel_file = Some(file.clone());
        let view = self.file_view(&file, ctx);
        view.update(ctx, |view, ctx| view.set_in_panel(true, ctx));
        let pane = ViewPane(view.clone());
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_right_panel(Some(Box::new(pane)), ctx);
            workspace.set_right_panel_open(true, ctx);
        });
        if focus {
            ctx.focus(&view);
        }
        self.save_panel(ctx);
    }

    /// The right panel lets its file go, and shows the thread view again. A file with unsent
    /// edits moves to a pinned tab in the background, so they aren't lost.
    fn release_panel_file(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(file) = self.panel_file.take() else {
            return;
        };
        let key = ChatKey::File(file.clone());
        if let Some(view) = self.file_views.get(&file.id).cloned() {
            view.update(ctx, |view, ctx| view.set_in_panel(false, ctx));
            if view.as_ref(ctx).is_edited(ctx) && self.tabs.position(&key).is_none() {
                self.tabs.keep(key.clone());
                self.after_tabs_change(ctx);
            }
        }
        if self.tabs.position(&key).is_none() {
            self.file_views.remove(&file.id);
            self.waiting_files.remove(&file.id);
        }
        if let (Some(thread), Some(workspace)) = (self.thread.clone(), self.workspace.clone()) {
            let pane = ViewPane(thread);
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_right_panel(Some(Box::new(pane)), ctx)
            });
        }
    }

    /// Closes the right panel's thread or edit history (the panel itself too).
    fn close_thread(&mut self, ctx: &mut ViewContext<Self>) {
        self.show_thread_pane(ctx);
        if let Some(thread) = &self.thread {
            thread.update(ctx, |thread, ctx| thread.set_thread(None, ctx));
        }
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_right_panel_open(false, ctx)
            });
        }
        self.save_panel(ctx);
    }

    /// Saves the open thread and the panel's width for the account.
    fn save_panel(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.tabs_restored {
            return;
        }
        let (Some(thread), Some(workspace)) = (&self.thread, &self.workspace) else {
            return;
        };
        let saved = SavedPanel {
            thread: thread.as_ref(ctx).thread().cloned(),
            width: Some(workspace.as_ref(ctx).right_panel_width(ctx)),
            file: self
                .panel_file
                .clone()
                .filter(|_| workspace.as_ref(ctx).is_right_panel_open()),
        };
        if let Ok(json) = serde_json::to_string(&saved) {
            Session::handle(ctx).update(ctx, |session, _| {
                session.set_ui_state(RIGHT_PANEL_KEY, Some(json))
            });
        }
    }

    /// Restores the right panel's width and thread (if its root post is known).
    fn restore_panel(&mut self, ctx: &mut ViewContext<Self>) {
        let session = Session::as_ref(ctx);
        let saved: SavedPanel = session
            .active()
            .and_then(|active| active.ui_state(RIGHT_PANEL_KEY))
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        let known = saved.thread.clone().filter(|root| {
            session
                .store()
                .and_then(|store| {
                    store
                        .read()
                        .ok()
                        .map(|store| store.posts.contains_key(root))
                })
                .unwrap_or(false)
        });
        if let (Some(width), Some(workspace)) = (saved.width, &self.workspace) {
            workspace.update(ctx, |workspace, ctx| {
                workspace.set_right_panel_width(width, ctx)
            });
        }
        if let Some(root) = known {
            self.open_thread(root, false, ctx);
        } else if let Some(file) = saved.file.filter(|file| {
            Session::as_ref(ctx)
                .store()
                .and_then(|store| store.read().ok())
                .is_some_and(|store| store.channels.contains_key(&file.channel))
        }) {
            self.show_file_in_panel(file, false, ctx);
        }
    }

    fn on_workspace_event(&mut self, event: &WorkspaceEvent, ctx: &mut ViewContext<Self>) {
        match *event {
            WorkspaceEvent::RightPanelClosed => {
                self.close_thread(ctx);
                self.focus_chat(ctx);
            }
            WorkspaceEvent::RightPanelResized => self.save_panel(ctx),
            WorkspaceEvent::AccountMenu => self.open_account_menu(ctx),
            WorkspaceEvent::ShowAccount(index) => self.show_account(index, ctx),
            WorkspaceEvent::AddAccount => {
                Session::handle(ctx).update(ctx, |session, ctx| session.add_account(ctx));
            }
            WorkspaceEvent::AccountDetails => {
                self.open_dialog(Dialog::Account, ctx);
                ctx.notify();
            }
            WorkspaceEvent::NewTab => self.open_switcher(ctx),
            WorkspaceEvent::OpenSettings => self.open_settings(ctx),
            WorkspaceEvent::OpenShortcuts => {
                self.open_settings(ctx);
                if let Some(settings) = &self.settings {
                    settings.update(ctx, |settings, ctx| {
                        settings.select_page(SettingsPage::Shortcuts, ctx)
                    });
                }
            }
            WorkspaceEvent::SettingsClosed => self.settings = None,
            WorkspaceEvent::CreateTheme(mode) => self.open_theme_creator(mode, ctx),
            WorkspaceEvent::DeleteTheme(ref kind) => {
                self.open_dialog(Dialog::DeleteTheme(kind.clone()), ctx);
                ctx.notify();
            }
            WorkspaceEvent::BannerAction => {
                if let Some(command) = self.banner_action.clone() {
                    Session::as_ref(ctx).send(command);
                }
            }
            WorkspaceEvent::ActivateTab(index) => {
                self.tabs.activate(index);
                self.after_tabs_change(ctx);
                self.focus_chat(ctx);
            }
            WorkspaceEvent::CloseTab(index) => {
                // A file with unsent edits asks first (in any of the tab's panes).
                let edited = self
                    .tabs
                    .tabs()
                    .get(index)
                    .and_then(|tab| {
                        tab.keys()
                            .into_iter()
                            .filter_map(ChatKey::file)
                            .find(|file| self.is_edited(file, ctx))
                    })
                    .cloned();
                if let Some(file) = edited {
                    self.open_dialog(
                        Dialog::DiscardEdits {
                            file: file.id,
                            name: file.name,
                            tab: true,
                        },
                        ctx,
                    );
                    ctx.notify();
                    return;
                }
                self.close_tab(index, ctx);
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::CloseOtherTabs(index) => {
                self.tabs.close_others(index);
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::CloseTabsToRight(index) => {
                // Edited files are pinned, so their edits stay.
                self.tabs.close_right(index);
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::RenameTab { index, ref title } => {
                self.tabs.rename(index, Some(title.clone()));
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::MoveTab { from, to } => {
                // The workspace moved the tab already; the order is saved with the tabs.
                self.tabs.move_tab(from, to);
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::TogglePinTab(index) => {
                self.tabs.toggle_pin(index);
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::ReopenClosedTab => {
                self.tabs.reopen();
                self.after_tabs_change(ctx);
            }
            WorkspaceEvent::PaneFocused(pane) => {
                let key = self
                    .shown_panes
                    .as_ref()
                    .and_then(|(layout, _)| layout.leaves().get(pane).map(|key| (*key).clone()));
                if let (Some(key), Some(index)) = (key, self.tabs.active())
                    && self.tabs.focus_pane(index, &key)
                {
                    self.pane_focused_by_workspace = true;
                    self.after_tabs_change(ctx);
                    self.pane_focused_by_workspace = false;
                }
            }
            WorkspaceEvent::SplitPane(direction) => {
                self.split_direction = Some(direction);
                self.open_switcher(ctx);
            }
            WorkspaceEvent::ClosePane => self.close_focused_pane(ctx),
            WorkspaceEvent::MovePaneOut => {
                if let (Some(index), Some(key)) =
                    (self.tabs.active(), self.tabs.active_key().cloned())
                    && self.tabs.move_pane_out(index, &key)
                {
                    self.after_tabs_change(ctx);
                    self.focus_chat(ctx);
                }
            }
            WorkspaceEvent::OpenBeside(index) => {
                if let Some(key) = self.tabs.tabs().get(index).map(|tab| tab.key.clone()) {
                    self.split_with(key, Direction::Right, ctx);
                }
            }
            WorkspaceEvent::PanesResized => {
                let Some(workspace) = &self.workspace else {
                    return;
                };
                let flexes = workspace.as_ref(ctx).pane_flexes();
                if let Some(index) = self.tabs.active() {
                    self.tabs.set_flexes(index, &flexes);
                }
                // Shown as they are already.
                if let Some((layout, _)) = &mut self.shown_panes {
                    layout.set_flexes(&flexes);
                }
                self.save_tabs(ctx);
            }
        }
    }

    /// Focuses the chat's tab, or opens one (MatterLite.md §10.7).
    fn open_chat(&mut self, channel: ChannelId, ctx: &mut ViewContext<Self>) {
        self.open_key(ChatKey::Channel(channel), ctx);
    }

    /// Focuses the tab of a chat or thread, or opens one.
    fn open_key(&mut self, key: ChatKey, ctx: &mut ViewContext<Self>) {
        use settings::Setting as _;
        self.tabs.set_cap(max_tabs(ctx));
        self.tabs.set_new_at_end(
            *ml_workspace::tab_settings::TabSettings::as_ref(ctx)
                .new_tab_placement
                .value()
                == ml_workspace::tab_settings::NewTabPlacement::AfterAllTabs,
        );
        self.tabs.open(key);
        self.after_tabs_change(ctx);
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| workspace.show_chat_content(ctx));
        }
        self.focus_chat(ctx);
    }

    /// Shows the Settings tab, opening it first if it isn't (Ctrl/Cmd+, or the ⚙ menu).
    fn open_settings(&mut self, ctx: &mut ViewContext<Self>) {
        let settings = match &self.settings {
            Some(settings) => settings.clone(),
            None => {
                let settings = ctx.add_typed_action_view(SettingsView::new);
                ctx.subscribe_to_view(&settings, |me, _, event, ctx| match *event {
                    SettingsViewEvent::ChooseTheme(mode) => {
                        if let Some(workspace) = &me.workspace {
                            workspace.update(ctx, |workspace, ctx| {
                                workspace.open_theme_chooser(Some(mode), ctx)
                            });
                        }
                    }
                    SettingsViewEvent::EditTheme => {
                        if let Some(workspace) = &me.workspace {
                            workspace
                                .update(ctx, |workspace, ctx| workspace.open_theme_editor(ctx));
                        }
                    }
                    SettingsViewEvent::CreateTheme(mode) => me.open_theme_creator(mode, ctx),
                });
                self.settings = Some(settings.clone());
                settings
            }
        };
        self.attach_settings(settings, true, ctx);
    }

    fn attach_settings(
        &mut self,
        settings: ViewHandle<SettingsView>,
        show: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| {
                workspace.open_settings_tab(Box::new(ViewPane(settings)), show, ctx)
            });
        }
    }

    /// A desktop notification for a new post, unless this window is focused on its chat (or
    /// its thread, for a reply under CRT) or notifications are off.
    /// A desktop notification for a new post in `account`: the shown account's are skipped
    /// while its chat is in view; another account's name its server.
    fn show_notification(
        &mut self,
        account: &str,
        notification: &mm_store::Notification,
        ctx: &mut ViewContext<Self>,
    ) {
        let chats = ChatSettings::as_ref(ctx);
        let (toast, flash) = (*chats.desktop_notifications, *chats.flash_window);
        if !toast && !flash {
            return;
        }
        let session = Session::as_ref(ctx);
        let shown = session
            .active()
            .is_some_and(|active| active.account_id == account);
        if shown && !notification.forced && self.looking_at(notification, ctx) {
            return;
        }
        // The taskbar button flashes until the window is focused (nothing while it is).
        if flash {
            ctx.request_user_attention();
        }
        if !toast {
            return;
        }
        let session = Session::as_ref(ctx);
        let Some(active) = session
            .running()
            .find(|active| active.account_id == account)
        else {
            return;
        };
        let server = (!shown).then(|| active.server_name());
        let Some(content) = active.store().read().ok().map(|store| {
            crate::notifications::user_notification(&store, account, notification, server)
        }) else {
            return;
        };
        ctx.send_desktop_notification(content, |_, error, _| {
            log::warn!("Couldn't show a notification: {error:?}");
        });
    }

    /// The window is focused and shows the notification's chat as the active tab, or its
    /// thread in a tab or in the right panel (`isThreadOpen`).
    fn looking_at(&self, notification: &mm_store::Notification, ctx: &ViewContext<Self>) -> bool {
        use warpui::SingletonEntity as _;
        if warpui::windowing::WindowManager::as_ref(ctx).active_window() != Some(self.window) {
            return false;
        }
        if notification.thread.as_str().is_empty() {
            return self.tabs.active_key() == Some(&ChatKey::Channel(notification.channel.clone()));
        }
        if self.tabs.active_key() == Some(&ChatKey::Thread(notification.thread.clone())) {
            return true;
        }
        let panel_open = self
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.as_ref(ctx).is_right_panel_open());
        panel_open
            && self
                .thread
                .as_ref()
                .is_some_and(|thread| thread.as_ref(ctx).thread() == Some(&notification.thread))
    }

    /// A menu of users or channels as a one-field dialog: the filter and list of a `select`
    /// with that `data_source`; its choice runs the menu's action.
    fn open_picker(
        &mut self,
        picker: Picker,
        name: &str,
        data_source: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let request = mm_model::OpenDialogRequest {
            dialog: mm_model::Dialog {
                callback_id: PICKER_CALLBACK.to_owned(),
                title: name.to_owned(),
                submit_label: "Select".to_owned(),
                elements: vec![mm_model::DialogElement {
                    display_name: if data_source == "users" {
                        "Person".to_owned()
                    } else {
                        "Channel".to_owned()
                    },
                    name: PICKER_FIELD.to_owned(),
                    element_type: "select".to_owned(),
                    data_source: data_source.to_owned(),
                    placeholder: "Type to filter".to_owned(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            // The post's chat: a `channels` menu lists its team's channels.
            channel_id: Session::as_ref(ctx)
                .store()
                .and_then(|store| store.read().ok())
                .and_then(|store| Some(store.posts.get(&picker.post)?.channel_id.to_string()))
                .unwrap_or_default(),
            ..Default::default()
        };
        self.open_interactive(Box::new(request), ctx);
        self.picker = Some(picker);
    }

    /// Shows an integration's dialog (a new one replaces the one open).
    fn open_interactive(
        &mut self,
        request: Box<mm_model::OpenDialogRequest>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.picker = None;
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let view = {
            let Ok(store) = store.read() else {
                return;
            };
            ctx.add_typed_action_view(|ctx| InteractiveDialog::new(request, &store, ctx))
        };
        ctx.subscribe_to_view(&view, |me, view, event, ctx| {
            // A menu's picker: its choice runs the menu's action in the chat it came from.
            if let Some(picker) = me.picker.clone() {
                if let DialogEvent::Submit(submission) = event
                    && let Some(selected) = submission.get(PICKER_FIELD).and_then(|v| v.as_str())
                {
                    let selected = selected.to_owned();
                    picker.view.update(ctx, |view, ctx| {
                        view.run_menu_choice(
                            picker.post,
                            picker.action,
                            picker.cookie,
                            selected,
                            ctx,
                        )
                    });
                }
                me.close_interactive(ctx);
                return;
            }
            let request = Box::new(view.as_ref(ctx).request().clone());
            match event {
                DialogEvent::Submit(submission) => {
                    Session::as_ref(ctx).send(Command::SubmitDialog {
                        dialog: request,
                        submission: submission.clone(),
                        cancelled: false,
                    });
                }
                DialogEvent::Cancel => {
                    // The integration hears about it only if it asked to.
                    if request.dialog.notify_on_cancel {
                        Session::as_ref(ctx).send(Command::SubmitDialog {
                            dialog: request,
                            submission: Default::default(),
                            cancelled: true,
                        });
                    }
                    me.close_interactive(ctx);
                }
            }
        });
        ctx.focus(&view);
        self.interactive = Some(view);
        ctx.notify();
    }

    /// The server's answer to the dialog: done (it closes), or errors to show in it.
    fn on_dialog_submitted(
        &mut self,
        callback_id: &str,
        result: &Result<mm_model::SubmitDialogResponse, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(view) = self.interactive.clone() else {
            return;
        };
        if view.as_ref(ctx).request().dialog.callback_id != callback_id {
            return;
        }
        match result {
            Ok(response) if response.error.is_empty() && response.errors.is_empty() => {
                self.close_interactive(ctx)
            }
            Ok(response) => {
                let (error, errors) = (response.error.clone(), response.errors.clone());
                view.update(ctx, |view, ctx| view.show_errors(Some(error), &errors, ctx));
            }
            Err(error) => {
                let error = error.clone();
                view.update(ctx, |view, ctx| {
                    view.show_errors(Some(error), &Default::default(), ctx)
                });
            }
        }
    }

    /// Shows "Create new theme from image" (M9 step 6); the new theme goes to `mode`'s setting.
    fn open_theme_creator(
        &mut self,
        mode: ml_themes::ThemeChooserMode,
        ctx: &mut ViewContext<Self>,
    ) {
        use ml_themes::theme_creator_dialog::{ThemeCreatorDialog, ThemeCreatorEvent};
        let view = ctx.add_typed_action_view(|ctx| ThemeCreatorDialog::new(mode, ctx));
        ctx.subscribe_to_view(&view, |me, _, event, ctx| match event {
            ThemeCreatorEvent::Close => {
                if me.theme_creator.take().is_some() {
                    me.focus_after_dialog(ctx);
                    ctx.notify();
                }
            }
        });
        ctx.focus(&view);
        self.theme_creator = Some(view);
        ctx.notify();
    }

    /// The keyboard goes back to the theme chooser if it is open, else to the chat.
    fn focus_after_dialog(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| workspace.focus_after_dialog(ctx));
        }
    }

    /// Shows "Choose a custom time" for the message in `view`'s composer; Schedule has that
    /// composer schedule it and keeps the time as the recently used custom one.
    fn open_schedule_dialog(
        &mut self,
        view: ViewHandle<ChannelView>,
        channel: ChannelId,
        has_files: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let dialog = ctx.add_typed_action_view(|ctx| ScheduleDialog::new(channel, has_files, ctx));
        ctx.subscribe_to_view(&dialog, |me, _, event, ctx| {
            let Some((_, chat)) = me.schedule.take() else {
                return;
            };
            if let ScheduleDialogEvent::Confirm { at, weekly_in } = event {
                let (at, weekly_in) = (*at, weekly_in.clone());
                chat.update(ctx, |chat, ctx| chat.schedule_message(at, weekly_in, ctx));
                // as the webapp's dialog does, whatever the server answers
                Session::as_ref(ctx).send(Command::SavePreferences(vec![mm_model::Preference {
                    user_id: Default::default(),
                    category: crate::schedule::CATEGORY.to_owned(),
                    name: crate::schedule::RECENT_CUSTOM_TIME.to_owned(),
                    value: crate::schedule::recent_preference(crate::schedule::now_ms(), at),
                }]));
            }
            ctx.focus(&chat);
            ctx.notify();
        });
        ctx.focus(&dialog);
        self.schedule = Some((dialog, view));
        ctx.notify();
    }

    fn close_interactive(&mut self, ctx: &mut ViewContext<Self>) {
        self.picker = None;
        if self.interactive.take().is_some() {
            self.focus_chat(ctx);
            ctx.notify();
        }
    }

    /// `/leave` in a private channel asks in the Channel tab, as the webapp's dialog; in a
    /// DM or GM the chat is closed in the sidebar and its tab goes.
    fn leave_chat(&mut self, channel: ChannelId, ctx: &mut ViewContext<Self>) {
        let private = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
            .and_then(|store| {
                Some(store.channels.get(&channel)?.channel_type == mm_model::ChannelType::Private)
            })
            .unwrap_or(false);
        if private {
            if let Some(workspace) = &self.workspace {
                workspace.update(ctx, |workspace, ctx| {
                    workspace.open_tool_panel_tab(ToolPanelTab::Channel, ctx)
                });
            }
            if let Some(pane) = &self.channel_pane {
                pane.update(ctx, |pane, ctx| pane.ask_leave(ctx));
            }
            return;
        }
        Session::as_ref(ctx).send(Command::CloseDirectChat(channel.clone()));
        if let Some(index) = self.tabs.position(&ChatKey::Channel(channel)) {
            self.close_tab(index, ctx);
            self.after_tabs_change(ctx);
        }
    }

    /// A command's `goto_location` (`applyIntegrationGotoLocation`): a chat, DM or post of
    /// this server opens here; anything else (a web address) in the browser.
    fn go_to_location(&mut self, location: &str, ctx: &mut ViewContext<Self>) {
        let session = Session::as_ref(ctx);
        let Some(server) = session
            .active()
            .map(|active| active.server.as_str().to_owned())
        else {
            return;
        };
        let target = session.store().and_then(|store| {
            let store = store.read().ok()?;
            let site = store
                .config
                .get("SiteURL")
                .filter(|site| !site.is_empty())
                .unwrap_or(&server)
                .to_owned();
            let link = crate::slash::site_link(location, &site)
                .or_else(|| crate::slash::site_link(location, &server))?;
            let team_id = |name: &str| {
                store
                    .teams
                    .values()
                    .find(|team| team.name == name)
                    .map(|team| team.id.clone())
            };
            Some(match link {
                crate::slash::SiteLink::Channel { team, name } => {
                    let team = team_id(&team)?;
                    let channel = store
                        .channels
                        .values()
                        .find(|channel| channel.team_id == team && channel.name == name)?;
                    Ok(channel.id.clone())
                }
                crate::slash::SiteLink::Direct { username, .. } => {
                    let user = store
                        .users
                        .values()
                        .find(|user| user.username == username)?;
                    let mut ids = [store.me.as_str().to_owned(), user.id.as_str().to_owned()];
                    ids.sort();
                    let name = ids.join("__");
                    let channel = store
                        .channels
                        .values()
                        .find(|channel| channel.name == name)?;
                    Ok(channel.id.clone())
                }
                crate::slash::SiteLink::Group { name, .. } => {
                    let channel = store
                        .channels
                        .values()
                        .find(|channel| channel.name == name)?;
                    Ok(channel.id.clone())
                }
                crate::slash::SiteLink::Permalink { post, .. } => {
                    let post = mm_model::PostId::from(post);
                    store.posts.contains_key(&post).then_some(())?;
                    Err(post)
                }
            })
        });
        match target {
            Some(Ok(channel)) => self.open_chat(channel, ctx),
            Some(Err(post)) => self.open_post(post, ctx),
            // Not a place here (or not known yet): the browser, for web addresses only.
            None if location.starts_with("https://") || location.starts_with("http://") => {
                ctx.open_url(location)
            }
            None => log::info!("command location not opened: {location}"),
        }
    }

    /// A clicked notification: a thread reply opens its thread, anything else its chat with
    /// the post shown.
    fn open_target(&mut self, target: crate::notifications::Target, ctx: &mut ViewContext<Self>) {
        if !target.thread.as_str().is_empty() {
            self.open_thread(target.thread, true, ctx);
        } else {
            self.open_chat(target.channel, ctx);
            self.show_post(target.post, ctx);
        }
    }

    /// Opens a post from the Activity tab: a reply under CRT in its thread, else its chat with
    /// the post shown.
    fn open_post(&mut self, post: mm_model::PostId, ctx: &mut ViewContext<Self>) {
        let target = Session::as_ref(ctx).store().and_then(|store| {
            let store = store.read().ok()?;
            let known = store.posts.get(&post)?;
            Some((
                known.channel_id.clone(),
                (!known.is_root() && store.crt_enabled()).then(|| known.root_id.clone()),
            ))
        });
        match target {
            Some((_, Some(root))) => self.open_thread(root, true, ctx),
            Some((channel, None)) => {
                self.open_chat(channel, ctx);
                self.show_post(post, ctx);
            }
            None => {}
        }
    }

    /// Opens the account menu with every signed-in account, in [`Session::ordered`] order.
    fn open_account_menu(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let session = Session::as_ref(ctx);
        let shown = session.active().map(|active| active.account_id.clone());
        let entries = session
            .ordered()
            .into_iter()
            .map(|active| account_entry(active, shown.as_deref()))
            .collect();
        workspace.update(ctx, |workspace, ctx| {
            workspace.open_account_menu(entries, ctx)
        });
    }

    /// Shows the signed-in account at `index` of [`Session::ordered`].
    fn show_account(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(id) = Session::as_ref(ctx)
            .ordered()
            .get(index)
            .map(|active| active.account_id.clone())
        else {
            return;
        };
        Session::handle(ctx).update(ctx, |session, ctx| session.show(&id, ctx));
    }

    /// The taskbar button's or dock icon's mark (`Store::app_unread`): the mention count, a
    /// dot for other unread messages, nothing when all is read, signed out, or
    /// `notifications.unread_badge` is off.
    fn update_app_badge(&mut self, ctx: &mut ViewContext<Self>) {
        use warpui::SingletonEntity as _;
        use warpui::platform::UnreadBadge;
        // Every signed-in account's, shown or not (M8 step 2c).
        let app = Session::as_ref(ctx).running().map(Active::unread).fold(
            mm_store::AppUnread::default(),
            |sum, unread| mm_store::AppUnread {
                mentions: sum.mentions + unread.mentions,
                unread: sum.unread || unread.unread,
            },
        );
        let mark = if app.mentions > 0 {
            UnreadBadge::Count(u32::try_from(app.mentions).unwrap_or(u32::MAX))
        } else if app.unread {
            UnreadBadge::Dot
        } else {
            UnreadBadge::None
        };
        // The tray icon follows the mark whatever the taskbar setting says.
        crate::unread_mark::UnreadMark::handle(ctx)
            .update(ctx, |unread, ctx| unread.set(mark, ctx));
        let badge = if *ChatSettings::as_ref(ctx).unread_badge {
            mark
        } else {
            UnreadBadge::None
        };
        if badge != self.app_badge {
            self.app_badge = badge;
            warpui::windowing::WindowManager::as_ref(ctx).set_unread_badge(self.window, badge);
        }
    }

    /// The Activity button's mark: the team's unread thread mentions, or a dot for unread
    /// threads (CRT).
    fn update_activity_badge(&mut self, ctx: &mut ViewContext<Self>) {
        let (Some(workspace), Some(chats)) = (self.workspace.clone(), self.chats.clone()) else {
            return;
        };
        let team = chats.as_ref(ctx).team().cloned();
        let badge = Session::as_ref(ctx)
            .store()
            .and_then(|store| {
                let store = store.read().ok()?;
                if !store.crt_enabled() {
                    return None;
                }
                let counts = store.thread_counts.get(&team?)?;
                Some(if counts.mentions > 0 {
                    TabBadge::Mentions(counts.mentions)
                } else if counts.unread_threads > 0 {
                    TabBadge::Dot
                } else {
                    TabBadge::None
                })
            })
            .unwrap_or(TabBadge::None);
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_tool_badge(ToolPanelTab::Activity, badge, ctx)
        });
    }

    /// Shows a post in the open chat (from the Channel tab's Pinned list or History); a reply
    /// under CRT shows in its thread.
    fn show_post(&mut self, post: mm_model::PostId, ctx: &mut ViewContext<Self>) {
        let thread = Session::as_ref(ctx).store().and_then(|store| {
            let store = store.read().ok()?;
            let known = store.posts.get(&post)?;
            (!known.is_root() && store.crt_enabled()).then(|| known.root_id.clone())
        });
        if let Some(root) = thread {
            self.open_thread(root, true, ctx);
            return;
        }
        if let Some(view) = &self.focused_chat_view() {
            let shown = view.update(ctx, |view, ctx| view.show_post(&post, ctx));
            if !shown {
                log::info!("post {post} isn't loaded in the chat");
            }
        }
    }

    /// Moves the focus to the open chat (its composer, once there is one).
    fn focus_chat(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(workspace) = &self.workspace {
            workspace.update(ctx, |workspace, ctx| workspace.focus_content(ctx));
        }
    }

    /// After any change to the tabs: tell the engine which chat is open, show it in the Chats
    /// tab, save the tabs and redraw them.
    fn after_tabs_change(&mut self, ctx: &mut ViewContext<Self>) {
        let active_key = self.tabs.active_key().cloned();
        // The engine views (and marks read) a chat tab's channel; a thread tab views none.
        let viewed = active_key.as_ref().and_then(ChatKey::channel).cloned();
        if viewed != self.open_channel {
            Session::as_ref(ctx).send(match &viewed {
                Some(channel) => Command::OpenChannel(channel.clone()),
                None => Command::CloseChannel,
            });
            self.open_channel = viewed;
        }
        // The Chats, Channel and History tabs follow the chat, or the thread's chat.
        let active = active_key.as_ref().and_then(|key| {
            let store = Session::as_ref(ctx).store()?.read().ok()?;
            key_channel(&store, key)
        });
        if let Some(chats) = &self.chats {
            chats.update(ctx, |chats, ctx| chats.show_channel(active.as_ref(), ctx));
        }
        if active_key.is_none()
            && let Some(view) = &self.channel
        {
            view.update(ctx, |view, ctx| view.set_key(None, ctx));
            self.shown_panes = None;
        }
        self.show_tab_content(ctx);
        if let Some(pane) = &self.channel_pane {
            let active = active.clone();
            pane.update(ctx, |pane, ctx| pane.set_channel(active, ctx));
        }
        if let Some(history) = &self.history {
            let active = active.clone();
            history.update(ctx, |history, ctx| history.set_channel(active, ctx));
        }
        if let Some(files) = &self.files {
            let active = active.clone();
            files.update(ctx, |files, ctx| files.set_channel(active, ctx));
        }
        self.save_tabs(ctx);
        self.sync_tabs(ctx);
        self.on_status_changed(ctx);
    }

    /// Restores the saved tabs once the account's chats are loaded.
    fn restore_tabs(&mut self, ctx: &mut ViewContext<Self>) {
        if self.tabs_restored || self.workspace.is_none() {
            return;
        }
        let session = Session::as_ref(ctx);
        let Some(active) = session.active().filter(|active| active.hydrated) else {
            return;
        };
        let saved = active.ui_state(TABS_KEY).map(str::to_owned);
        let Some(store) = session.store().and_then(|store| store.read().ok()) else {
            return;
        };
        if store.channels.is_empty() {
            return;
        }
        let tabs = saved
            .map(|json| ChatTabs::from_json(&json, max_tabs(ctx), |key| key_exists(&store, key)));
        drop(store);
        self.tabs_restored = true;
        if let Some(tabs) = tabs {
            self.tabs = tabs;
        }
        self.after_tabs_change(ctx);
        self.restore_panel(ctx);
        // Back where the user left off, with the keyboard in the chat; without a chat, in the
        // workspace, so its shortcuts (Ctrl+K, Ctrl+,) work (the window focuses the root view
        // when it opens, M9 step 7d).
        if self.tabs.active_key().is_some() {
            self.focus_chat(ctx);
        } else if let Some(workspace) = self.workspace.clone() {
            ctx.focus(&workspace);
        }
    }

    /// Closes the tabs of chats I'm no longer in and of deleted threads.
    fn drop_gone_tabs(&mut self, ctx: &mut ViewContext<Self>) {
        let removed = match Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
        {
            Some(store) => self.tabs.retain(|key| key_exists(&store, key)),
            None => return,
        };
        if !removed.is_empty() {
            self.after_tabs_change(ctx);
        }
    }

    /// Closes the right panel's thread when its root was deleted (by anyone) or its channel
    /// left, as `drop_gone_tabs` does for thread tabs.
    fn close_gone_thread(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(root) = self
            .thread
            .as_ref()
            .and_then(|thread| thread.as_ref(ctx).thread().cloned())
        else {
            return;
        };
        let gone = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
            .is_some_and(|store| !key_exists(&store, &ChatKey::Thread(root)));
        if gone {
            self.close_thread(ctx);
            self.focus_chat(ctx);
        }
    }

    /// Relabels the tabs from the store (names, icons, unread counts).
    fn sync_tabs(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let theme = Appearance::as_ref(ctx).theme();
        let palette = theme.chat();
        let offline = theme.sub_text_color(theme.background()).into_solid();
        let active = self.tabs.active();
        let session = Session::as_ref(ctx);
        let specs: Vec<TabSpec> = match session.store().and_then(|store| store.read().ok()) {
            Some(store) => self
                .tabs
                .tabs()
                .iter()
                .enumerate()
                .map(|(index, tab)| {
                    let mut spec = tab_spec(&store, tab, Some(index) == active, &palette, offline);
                    // A split tab (M9 step 9): the focused pane's chat, the others' unread
                    // marks, and every pane in the tooltip.
                    if let Some(panes) = &tab.panes {
                        let mut titles = Vec::new();
                        for key in panes.leaves() {
                            let mut pane = tab.clone();
                            pane.key = key.clone();
                            pane.panes = None;
                            let other =
                                tab_spec(&store, &pane, Some(index) == active, &palette, offline);
                            if *key != tab.key {
                                spec.badge = merge_badges(spec.badge, other.badge);
                                spec.unread |= other.unread;
                            }
                            titles.push(other.title);
                        }
                        spec.tooltip =
                            format!("{} \u{2014} split: {}", spec.tooltip, titles.join(" | "));
                    }
                    // A name of the tab's own (M9 step 8b): the tooltip still names the chat.
                    if let Some(title) = &tab.title {
                        spec.tooltip = format!("{title} \u{2014} {}", spec.tooltip_or_title());
                        spec.title = title.clone();
                    }
                    // Unsent edits: a dot before the file's name.
                    if let Some(file) = tab.key.file()
                        && self
                            .file_views
                            .get(&file.id)
                            .is_some_and(|view| view.as_ref(ctx).is_edited(ctx))
                    {
                        spec.title = format!("● {}", spec.title);
                    }
                    spec.typing = tab.keys().into_iter().any(|key| {
                        let (channel, root) = match key {
                            ChatKey::Channel(channel) => {
                                (Some(channel.clone()), Default::default())
                            }
                            ChatKey::Thread(root) => (key_channel(&store, key), root.clone()),
                            ChatKey::File(_) => (None, Default::default()),
                        };
                        channel
                            .zip(session.active())
                            .is_some_and(|(channel, session)| {
                                !session.typing(&channel, &root).is_empty()
                            })
                    });
                    spec
                })
                .collect(),
            None => Vec::new(),
        };
        let recent = self.tabs.recent_order();
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_recent(recent);
            workspace.set_tabs(specs, active, ctx)
        });
    }

    fn open_switcher(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(switcher) = self.switcher.clone() else {
            return;
        };
        self.switcher_open = true;
        let placeholder = match self.split_direction {
            Some(_) => "Find a chat for the new pane",
            None => "Find a chat by name",
        };
        switcher.update(ctx, |switcher, ctx| switcher.reset(placeholder, ctx));
        ctx.focus(&switcher);
        ctx.notify();
    }

    fn close_switcher(&mut self, ctx: &mut ViewContext<Self>) {
        if self.switcher_open {
            self.switcher_open = false;
            if let Some(workspace) = &self.workspace {
                ctx.focus(workspace);
            }
            ctx.notify();
        }
    }

    fn on_status_changed(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(workspace) = self.workspace.clone() else {
            ctx.notify();
            return;
        };
        let session = Session::as_ref(ctx);
        let Some(active) = session.active() else {
            return;
        };
        let badge = account_badge(active, session);
        let lines = status_lines(active, session);
        let connection = active.connection;
        let paused = active.sync.paused;
        let server = active
            .server
            .as_str()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        if self.connection != Some(connection) {
            self.connection = Some(connection);
            self.retry_at = match connection {
                ConnectionState::Offline { retry_in } => Some(Instant::now() + retry_in),
                _ => None,
            };
            if connection == ConnectionState::Online {
                self.was_online = true;
            }
        }
        let (banner, action) = match connection {
            ConnectionState::Offline { .. } => {
                let seconds = self.retry_at.map_or(0, |at| {
                    at.saturating_duration_since(Instant::now())
                        .as_secs_f32()
                        .ceil() as u64
                });
                let text = if seconds > 0 {
                    format!("No connection to {server}. Retrying in {seconds} s.")
                } else {
                    format!("No connection to {server}. Reconnecting…")
                };
                self.start_ticking(ctx);
                (
                    Some(Banner {
                        text,
                        action: Some("Retry now".to_owned()),
                        warning: true,
                    }),
                    Some(Command::ReconnectNow),
                )
            }
            ConnectionState::Connecting if self.was_online => (
                Some(Banner {
                    text: format!("Reconnecting to {server}…"),
                    action: None,
                    warning: true,
                }),
                None,
            ),
            _ if paused => (
                Some(Banner {
                    text: "Background sync is paused; new messages still arrive.".to_owned(),
                    action: Some("Resume sync".to_owned()),
                    warning: false,
                }),
                Some(Command::ResumeSync),
            ),
            _ => (None, None),
        };
        self.banner_action = action;
        workspace.update(ctx, |workspace, ctx| {
            workspace.set_account(Some(badge), ctx);
            workspace.set_placeholder(lines, ctx);
            workspace.set_banner(banner, ctx);
        });
        ctx.notify();
    }

    /// Updates the countdown in the banner every second while offline.
    fn start_ticking(&mut self, ctx: &mut ViewContext<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(Duration::from_secs(1)).await },
            |me, _, ctx| {
                me.ticking = false;
                if matches!(me.connection, Some(ConnectionState::Offline { .. })) {
                    me.on_status_changed(ctx);
                }
            },
        );
    }

    /// Shows an error from the engine (a message not sent, a setting not saved) until it is
    /// dismissed or for a while.
    fn show_error(&mut self, message: String, ctx: &mut ViewContext<Self>) {
        if self.workspace.is_none() {
            return;
        }
        self.errors.retain(|error| *error != message);
        self.errors.push(message);
        if self.errors.len() > MAX_ERRORS {
            self.errors.remove(0);
        }
        self.errors_shown += 1;
        let shown = self.errors_shown;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(ERROR_TIME).await },
            move |me, _, ctx| {
                if me.errors_shown == shown {
                    me.errors.clear();
                    ctx.notify();
                }
            },
        );
        ctx.notify();
    }

    /// "Saved notes.md in Downloads" after Save as… put a file in the download folder, until
    /// dismissed or for a while.
    fn show_saved(&mut self, path: std::path::PathBuf, ctx: &mut ViewContext<Self>) {
        self.saved = Some(path);
        self.saved_shown += 1;
        let shown = self.saved_shown;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(ERROR_TIME).await },
            move |me, _, ctx| {
                if me.saved_shown == shown {
                    me.saved = None;
                    ctx.notify();
                }
            },
        );
        ctx.notify();
    }

    fn render_saved(&self, path: &std::path::Path, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let chat = theme.chat();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let name = |path: Option<&std::path::Path>| {
            path.and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let message = format!("Saved {} in {}", name(Some(path)), name(path.parent()));
        let link = |state: &MouseStateHandle, label: &'static str, action: RootAction| {
            Hoverable::new(state.clone(), move |state| {
                use warpui::fonts::Weight;
                let weight = if state.is_hovered() {
                    Weight::Bold
                } else {
                    Weight::Normal
                };
                crate::steady_text::steady_text(
                    label,
                    font,
                    size - 1.,
                    chat.link,
                    weight,
                    Weight::Bold,
                )
            })
            .with_cursor(warpui::platform::Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action))
            .finish()
        };
        Container::new(
            Flex::row()
                .with_spacing(12.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    ConstrainedBox::new(Text::new(message, font, size).with_color(text).finish())
                        .with_max_width(ERROR_WIDTH)
                        .finish(),
                )
                .with_child(link(
                    &self.saved_folder,
                    "Show in folder",
                    RootAction::ShowSavedInFolder,
                ))
                .with_child(link(&self.saved_close, "Dismiss", RootAction::DismissSaved))
                .finish(),
        )
        .with_uniform_padding(12.)
        .with_background(theme.surface_1())
        .with_border(Border::left(4.).with_border_fill(theme.accent()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
    }

    fn render_errors(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let chat = theme.chat();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);
        for error in &self.errors {
            column.add_child(
                Text::new(error.clone(), font, size)
                    .with_color(text)
                    .finish(),
            );
        }
        let close = Hoverable::new(self.error_close.clone(), move |state| {
            use warpui::fonts::Weight;
            let weight = if state.is_hovered() {
                Weight::Bold
            } else {
                Weight::Normal
            };
            crate::steady_text::steady_text(
                "Dismiss",
                font,
                size - 1.,
                chat.link,
                weight,
                Weight::Bold,
            )
        })
        .with_cursor(warpui::platform::Cursor::PointingHand)
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(RootAction::DismissError))
        .finish();
        Container::new(
            Flex::row()
                .with_spacing(12.)
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_child(
                    ConstrainedBox::new(column.finish())
                        .with_max_width(ERROR_WIDTH)
                        .finish(),
                )
                .with_child(close)
                .finish(),
        )
        .with_uniform_padding(12.)
        .with_background(theme.surface_1())
        .with_border(Border::left(4.).with_border_color(chat.error_text))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
    }

    fn render_dialog(&self, active: &Active, app: &AppContext) -> Option<Box<dyn Element>> {
        let appearance = Appearance::as_ref(app);
        // The engine's questions come first: nothing syncs until they're answered.
        if active.server_changed {
            return Some(self.render_server_changed(active, appearance));
        }
        if let Some(notice) = active.notices.first() {
            return Some(self.render_notice(notice, appearance));
        }
        match self.dialog.as_ref()? {
            Dialog::Account => Some(self.render_account(active, app, appearance)),
            Dialog::DeletePost { replies, .. } => {
                Some(self.render_delete_post(*replies, appearance))
            }
            Dialog::ReactionLimit => Some(self.render_reaction_limit(appearance)),
            Dialog::OpenExecutable(path) => Some(self.render_open_executable(path, appearance)),
            Dialog::DiscardEdits { name, .. } => Some(self.render_discard_edits(name, appearance)),
            Dialog::DeleteTheme(kind) => Some(self.render_delete_theme(kind, appearance)),
            Dialog::RestoreVersion { message, .. } => {
                Some(self.render_restore_version(message, appearance))
            }
        }
    }

    fn render_account(
        &self,
        active: &Active,
        app: &AppContext,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let user = &active.user;
        let mut lines = vec![format!(
            "Signed in as @{} on {}",
            user.username,
            active.server.as_str()
        )];
        let name = mm_store::full_name(user);
        if !name.is_empty() {
            lines.push(name);
        }
        lines.push(connection_text(active));
        lines.push(sync_text(active));
        if let Some(account) = Session::as_ref(app)
            .accounts()
            .iter()
            .find(|account| account.dir.ends_with(&active.account_id))
        {
            lines.push(format!("Local data: {}", format_size(account.size)));
        }
        lines.push(
            "Logging out keeps the messages cached on this computer, so the next login opens \
             at once. Delete them to free the space or when this computer isn't yours."
                .to_owned(),
        );
        if active.access_token {
            lines.push(
                "You signed in with a personal access token. Logging out removes it from this \
                 computer; it stays valid on the server until you revoke it in the web app \
                 (Profile › Security)."
                    .to_owned(),
            );
        }
        let busy = active.logging_out;
        let (sync_label, sync_action) = if active.sync.paused {
            ("Resume sync", RootAction::ResumeSync)
        } else {
            ("Pause sync", RootAction::PauseSync)
        };
        let buttons = vec![
            self.button(
                &self.buttons.sync,
                sync_label,
                false,
                busy,
                sync_action,
                appearance,
            ),
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                busy,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.log_out_delete,
                "Log out and delete local data",
                false,
                busy,
                RootAction::LogOut { delete_data: true },
                appearance,
            ),
            self.button(
                &self.buttons.log_out,
                "Log out",
                true,
                busy,
                RootAction::LogOut { delete_data: false },
                appearance,
            ),
        ];
        self.dialog("Account", lines, buttons, true, appearance)
    }

    fn render_server_changed(&self, active: &Active, appearance: &Appearance) -> Box<dyn Element> {
        let lines = vec![
            format!(
                "{} looks like a different server than the one these messages were cached from: \
                 it was reset, reinstalled or restored from a backup.",
                active.server.as_str()
            ),
            "Start fresh to download everything again; the old local copy is kept as an \
             archive folder. Keep the local copy only if the server was restored from a backup \
             of the same installation."
                .to_owned(),
        ];
        let buttons = vec![
            self.button(
                &self.buttons.keep_cache,
                "Keep the local copy",
                false,
                false,
                RootAction::ResolveServerChange(ServerChange::KeepCache),
                appearance,
            ),
            self.button(
                &self.buttons.start_fresh,
                "Start fresh",
                true,
                false,
                RootAction::ResolveServerChange(ServerChange::ArchiveAndStartFresh),
                appearance,
            ),
        ];
        self.dialog("The server has changed", lines, buttons, false, appearance)
    }

    /// "Discard your changes?" before an edited file's tab closes.
    fn render_discard_edits(&self, name: &str, appearance: &Appearance) -> Box<dyn Element> {
        let lines = vec![format!(
            "Your changes to {name} haven't been sent or saved. Closing the file discards them."
        )];
        let buttons = vec![
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                false,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.delete,
                "Discard and close",
                true,
                false,
                RootAction::DiscardAndClose,
                appearance,
            ),
        ];
        self.dialog("Discard your changes?", lines, buttons, true, appearance)
    }

    /// Warp's "Are you sure you want to delete this theme?" (M9 step 6).
    fn render_delete_theme(
        &self,
        kind: &ml_themes::ThemeKind,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let mut lines = vec!["This will permanently delete the theme.".to_owned()];
        if let ml_themes::ThemeKind::Custom(custom) | ml_themes::ThemeKind::CustomBase16(custom) =
            kind
        {
            lines.push(format!("{}: {}", custom.name(), custom.path().display()));
        }
        let buttons = vec![
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                false,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.delete,
                "Delete theme",
                true,
                false,
                RootAction::DeleteTheme,
                appearance,
            ),
        ];
        self.dialog(
            "Are you sure you want to delete this theme?",
            lines,
            buttons,
            true,
            appearance,
        )
    }

    /// "Open this file?" before the system runs a program from a chat (§14.3).
    fn render_open_executable(
        &self,
        path: &std::path::Path,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let lines = vec![
            format!("{name} is a program or script. Opening it lets it run on this computer."),
            "Open it only if you trust the person who sent it.".to_owned(),
        ];
        let buttons = vec![
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                false,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.delete,
                "Open",
                true,
                false,
                RootAction::OpenFile,
                appearance,
            ),
        ];
        self.dialog("Open this file?", lines, buttons, true, appearance)
    }

    /// The webapp's "Confirm Post Delete" dialog.
    fn render_delete_post(&self, replies: i64, appearance: &Appearance) -> Box<dyn Element> {
        let mut lines = vec!["Are you sure you want to delete this message?".to_owned()];
        match replies {
            0 => {}
            1 => lines.push("This message has 1 reply; it is deleted too.".to_owned()),
            n => lines.push(format!(
                "This message has {n} replies; they are deleted too."
            )),
        }
        let buttons = vec![
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                false,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.delete,
                "Delete",
                true,
                false,
                RootAction::DeletePost,
                appearance,
            ),
        ];
        self.dialog("Delete message", lines, buttons, true, appearance)
    }

    /// The webapp's `RestorePostModal`: the version's text, Cancel and Restore.
    fn render_restore_version(&self, message: &str, appearance: &Appearance) -> Box<dyn Element> {
        const SHOWN: usize = 400;
        let mut text: String = message.chars().take(SHOWN).collect();
        if message.chars().count() > SHOWN {
            text.push('…');
        }
        let buttons = vec![
            self.button(
                &self.buttons.cancel,
                "Cancel",
                false,
                false,
                RootAction::CloseDialog,
                appearance,
            ),
            self.button(
                &self.buttons.restore,
                "Restore",
                true,
                false,
                RootAction::RestoreVersion,
                appearance,
            ),
        ];
        self.dialog(
            "Restore this version?",
            vec![text],
            buttons,
            true,
            appearance,
        )
    }

    /// The webapp's `ReactionLimitReachedModal` (the end-user text).
    fn render_reaction_limit(&self, appearance: &Appearance) -> Box<dyn Element> {
        let buttons = vec![self.button(
            &self.buttons.ok,
            "OK",
            true,
            false,
            RootAction::CloseDialog,
            appearance,
        )];
        self.dialog(
            "You've reached the reaction limit",
            vec![
                "Oops! It looks like we've hit a ceiling on emoji reactions for this message. \
                 Please contact your system administrator for any adjustments to this limit."
                    .to_owned(),
            ],
            buttons,
            true,
            appearance,
        )
    }

    fn render_notice(&self, notice: &str, appearance: &Appearance) -> Box<dyn Element> {
        let buttons = vec![self.button(
            &self.buttons.ok,
            "OK",
            true,
            false,
            RootAction::DismissNotice,
            appearance,
        )];
        self.dialog(
            "MatterLite",
            vec![notice.to_owned()],
            buttons,
            false,
            appearance,
        )
    }

    fn button(
        &self,
        button: &button::Button,
        label: &'static str,
        primary: bool,
        disabled: bool,
        action: RootAction,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme: &dyn button::Theme = if primary {
            &button::themes::Primary
        } else {
            &button::themes::Secondary
        };
        // what a click does (ReportedIssues.md UI-002); Esc closes the dialog, as Cancel
        let tooltip = button::Tooltip::plain(dialog_tooltip(&action)).with_keys(
            matches!(action, RootAction::CloseDialog)
                .then(|| warpui::keymap::Keystroke::parse("escape").ok())
                .flatten(),
        );
        button.render(
            appearance,
            button::Params {
                content: button::Content::Label(label.into()),
                theme,
                options: button::Options {
                    disabled,
                    on_click: Some(Box::new(move |ctx, _, _| ctx.dispatch_typed_action(action))),
                    tooltip: Some(tooltip),
                    ..button::Options::default(appearance)
                },
            },
        )
    }

    fn dialog(
        &self,
        title: &'static str,
        lines: Vec<String>,
        buttons: Vec<Box<dyn Element>>,
        dismissible: bool,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text_color = theme.main_text_color(theme.surface_1()).into_solid();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.);
        for line in lines {
            body.add_child(Text::new(line, font, size).with_color(text_color).finish());
        }
        let body = Container::new(body.finish())
            .with_horizontal_padding(dialog::HORIZONTAL_PADDING)
            .with_padding_bottom(dialog::BASE_PADDING)
            .finish();
        let footer = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_spacing(8.)
            .with_children(buttons)
            .finish();
        self.buttons.dialog.render(
            appearance,
            dialog::Params {
                title: title.into(),
                content: Box::new(move |_: &Appearance| body),
                options: dialog::Options {
                    width: Some(DIALOG_WIDTH),
                    on_dismiss: dismissible.then(|| -> dialog::DismissHandler {
                        std::sync::Arc::new(|ctx, _| {
                            ctx.dispatch_typed_action(RootAction::CloseDialog)
                        })
                    }),
                    dismiss_keystroke: None,
                    footer: Some(Box::new(move |_: &Appearance| footer)),
                },
            },
        )
    }
}

/// One or two letters for an account's round button: the user's initials, else the first
/// letter of the username.
fn initials(user: &mm_model::User) -> String {
    let initials: String = [&user.first_name, &user.last_name]
        .iter()
        .filter_map(|name| name.chars().next())
        .collect();
    let initials = if initials.is_empty() {
        user.username.chars().take(1).collect()
    } else {
        initials
    };
    initials.to_uppercase()
}

/// An account's row in the account menu (M8 step 2b).
fn account_entry(active: &Active, shown: Option<&str>) -> ml_workspace::AccountEntry {
    use ml_workspace::AccountMark;
    let unread = active.unread();
    ml_workspace::AccountEntry {
        initials: initials(&active.user),
        name: format!("@{}", active.user.username),
        server: active.server_name().to_owned(),
        mark: if unread.mentions > 0 {
            AccountMark::Count(u32::try_from(unread.mentions).unwrap_or(u32::MAX))
        } else if unread.unread {
            AccountMark::Dot
        } else {
            AccountMark::None
        },
        current: shown == Some(active.account_id.as_str()),
    }
}

/// The account button: initials and a connection dot.
/// What a click on a dialog's button does, for its tooltip.
fn dialog_tooltip(action: &RootAction) -> &'static str {
    match action {
        RootAction::CloseDialog => "Close without doing anything",
        RootAction::LogOut { delete_data: true } => {
            "Sign out and delete the account's messages and files on this computer"
        }
        RootAction::LogOut { .. } => {
            "Sign out; this computer keeps the account's messages and files"
        }
        RootAction::ResolveServerChange(ServerChange::KeepCache) => {
            "Keep the messages saved on this computer and go on syncing"
        }
        RootAction::ResolveServerChange(_) => {
            "Put the saved messages aside and sync the server from the start"
        }
        RootAction::DismissNotice => "Close the notice",
        RootAction::DiscardAndClose => "Drop the changes and close the file",
        RootAction::DeleteTheme => "Delete the theme's file",
        RootAction::OpenFile => "Open the file with its app",
        RootAction::DeletePost => "Delete the message on the server",
        RootAction::RestoreVersion => "Make this version the message's text again",
        RootAction::PauseSync => "Stop syncing until you resume it",
        RootAction::ResumeSync => "Sync again",
        _ => "",
    }
}

fn account_badge(active: &Active, session: &Session) -> AccountBadge {
    use ml_workspace::AccountMark;
    let user = &active.user;
    let (mentions, unread) = session
        .running()
        .filter(|other| other.account_id != active.account_id)
        .map(Active::unread)
        .fold((0, false), |(mentions, unread), other| {
            (mentions + other.mentions, unread || other.unread)
        });
    let mut tooltip = format!("@{} · {}", user.username, connection_text(active));
    if mentions > 0 {
        tooltip.push_str(&format!(" · {mentions} mentions in other accounts"));
    } else if unread {
        tooltip.push_str(" · unread in other accounts");
    }
    AccountBadge {
        initials: initials(user),
        tooltip,
        others: if mentions > 0 {
            AccountMark::Count(u32::try_from(mentions).unwrap_or(u32::MAX))
        } else if unread {
            AccountMark::Dot
        } else {
            AccountMark::None
        },
        status: match active.connection {
            ConnectionState::Online => ConnectionStatus::Online,
            ConnectionState::Connecting => ConnectionStatus::Connecting,
            ConnectionState::Offline { .. } => ConnectionStatus::Offline,
        },
    }
}

/// The eager sync's progress for the Account dialog.
pub(crate) fn sync_text(active: &Active) -> String {
    let sync = active.sync;
    if sync.paused {
        return "Background sync: paused (new messages still arrive)".to_owned();
    }
    let files = files_text(&sync);
    if sync.queued + sync.running > 0 || sync.backfilling > 0 {
        format!(
            "Background sync: {} requests queued, {} running, {} chats loading older history{files}",
            sync.queued, sync.running, sync.backfilling
        )
    } else if !files.is_empty() {
        format!("Background sync: messages up to date{files}")
    } else if active.ready {
        "Background sync: up to date".to_owned()
    } else {
        "Background sync: waiting for the connection".to_owned()
    }
}

/// " · 412 files queued, 3 downloading · 20 files to index", or nothing when no attachment
/// is waiting.
fn files_text(sync: &mm_sync::SyncStatus) -> String {
    let downloads = match (sync.files_queued, sync.files_running) {
        (0, 0) => String::new(),
        (queued, 0) => format!(" · {} queued", count(queued, "file")),
        (queued, running) => format!(" · {} queued, {running} downloading", count(queued, "file")),
    };
    match sync.texts_queued {
        0 => downloads,
        texts => format!("{downloads} · {} to index", count(texts, "file")),
    }
}

fn connection_text(active: &Active) -> String {
    match active.connection {
        ConnectionState::Online if active.ready => "Connected".to_owned(),
        ConnectionState::Online | ConnectionState::Connecting => "Connecting…".to_owned(),
        ConnectionState::Offline { retry_in } => {
            format!("Offline, retrying in {} s", retry_in.as_secs().max(1))
        }
    }
}

/// What the placeholder chat area shows until the chat views exist (M3 steps 3–6).
fn status_lines(active: &Active, session: &Session) -> Vec<String> {
    let mut lines = vec![format!(
        "@{} on {} · {}",
        active.user.username,
        active.server.as_str(),
        connection_text(active)
    )];
    if let Some(store) = session.store()
        && let Ok(store) = store.read()
    {
        lines.push(format!(
            "{} · {} · {} cached",
            count(store.teams.len(), "team"),
            count(store.channels.len(), "channel"),
            count(store.posts.len(), "post")
        ));
    }
    let sync = active.sync;
    if sync.paused {
        lines.push("Sync paused".to_owned());
    } else if sync.queued + sync.running > 0 || sync.backfilling > 0 {
        lines.push(format!(
            "Syncing: {} queued, {} running, {} channels backfilling{}",
            sync.queued,
            sync.running,
            sync.backfilling,
            files_text(&sync)
        ));
    } else if active.ready {
        lines.push("Everything is synced.".to_owned());
    }
    lines
}

fn max_tabs(app: &AppContext) -> usize {
    *ChatSettings::as_ref(app).max_open_tabs.value()
}

fn affects_tabs(delta: &StoreDelta) -> bool {
    matches!(
        delta,
        StoreDelta::ChannelChanged(_)
            | StoreDelta::MemberChanged(_)
            | StoreDelta::MarkedRead { .. }
            | StoreDelta::StatusChanged(_)
            | StoreDelta::UserChanged(_)
            | StoreDelta::NamesChanged
            | StoreDelta::PreferencesChanged
            | StoreDelta::CrtChanged
            | StoreDelta::ThreadChanged(_)
            | StoreDelta::ThreadCountsChanged(_)
    )
}

/// Whether a tab's chat is still there: a channel I'm a member of, or a thread whose root is
/// known in one.
fn key_exists(store: &Store, key: &ChatKey) -> bool {
    match key {
        ChatKey::Channel(channel) => store.channel_members.contains_key(channel),
        ChatKey::Thread(root) => store
            .posts
            .get(root)
            .is_some_and(|post| store.channel_members.contains_key(&post.channel_id)),
        // A file stays while I'm in its chat (it downloads again if it must).
        ChatKey::File(file) => store.channel_members.contains_key(&file.channel),
    }
}

/// The channel of a tab: its own, or its thread's.
fn key_channel(store: &Store, key: &ChatKey) -> Option<ChannelId> {
    match key {
        ChatKey::Channel(channel) => Some(channel.clone()),
        ChatKey::Thread(root) => store.posts.get(root).map(|post| post.channel_id.clone()),
        // A file from no chat (none known) leaves the panes without one.
        ChatKey::File(file) => {
            Some(file.channel.clone()).filter(|channel| !channel.as_str().is_empty())
        }
    }
}

/// The image lightbox's state.
struct Lightbox {
    images: Vec<mm_model::FileInfo>,
    index: usize,
    component: ui_components::lightbox::Lightbox,
}

/// What a chat's tab shows: icon, name, and a mention count or unread dot (not on the active
/// tab, which is being read).
fn tab_spec(
    store: &Store,
    tab: &Tab,
    active: bool,
    palette: &ml_themes::ChatColors,
    offline: warpui::color::ColorU,
) -> TabSpec {
    let channel = match &tab.key {
        ChatKey::Channel(channel) => channel,
        ChatKey::Thread(root) => return thread_tab_spec(store, tab, root, active),
        ChatKey::File(file) => {
            return TabSpec {
                title: file.name.clone(),
                leading: TabLeading::Icon(Icon::File),
                badge: TabBadge::None,
                unread: false,
                pinned: tab.pinned,
                typing: false,
                tooltip: format!("File: {}", file.name),
            };
        }
    };
    let icon = crate::chats::channel_icon(store, channel);
    let kind = match icon {
        ChannelIcon::Public => "Public channel".to_owned(),
        ChannelIcon::Private => "Private channel".to_owned(),
        ChannelIcon::Archived => "Archived channel".to_owned(),
        ChannelIcon::Group(members) => format!("Group message, {members} people"),
        ChannelIcon::Direct(_) => "Direct message".to_owned(),
    };
    let leading = match icon {
        ChannelIcon::Public => TabLeading::Icon(Icon::Hash),
        ChannelIcon::Private => TabLeading::Icon(Icon::Lock),
        ChannelIcon::Archived => TabLeading::Icon(Icon::Archive),
        ChannelIcon::Group(members) => TabLeading::Count(members),
        ChannelIcon::Direct(presence) => match presence {
            Presence::Online => TabLeading::Status {
                color: palette.online,
                filled: true,
            },
            Presence::Away => TabLeading::Status {
                color: palette.away,
                filled: true,
            },
            Presence::Dnd => TabLeading::Status {
                color: palette.dnd,
                filled: true,
            },
            Presence::Offline => TabLeading::Status {
                color: offline,
                filled: false,
            },
        },
    };
    let unread = store.channel_unread(channel).unwrap_or_default();
    let badge = if active {
        TabBadge::None
    } else if unread.mentions > 0 {
        TabBadge::Mentions(unread.mentions)
    } else if unread.is_unread() {
        TabBadge::Dot
    } else {
        TabBadge::None
    };
    let title = store
        .channel_name(channel)
        .unwrap_or_else(|| channel.to_string());
    let mut tooltip = format!("{title} · {kind}");
    match unread.mentions {
        0 => {}
        1 => tooltip.push_str(" · 1 mention"),
        many => tooltip.push_str(&format!(" · {many} mentions")),
    }
    TabSpec {
        title,
        leading,
        badge,
        unread: !active && unread.is_unread(),
        pinned: tab.pinned,
        typing: false,
        tooltip,
    }
}

/// A thread's tab: the thread icon, the start of its root post, and its unread replies and
/// mentions (CRT, followed threads).
fn thread_tab_spec(store: &Store, tab: &Tab, root: &mm_model::PostId, active: bool) -> TabSpec {
    let title = store
        .posts
        .get(root)
        .map_or_else(|| "Thread".to_owned(), |post| thread_title(&post.message));
    let (mentions, unread) = store.thread_states.get(root).map_or((0, false), |state| {
        (state.unread_mentions, state.unread_replies > 0)
    });
    let badge = if active {
        TabBadge::None
    } else if mentions > 0 {
        TabBadge::Mentions(mentions)
    } else if unread {
        TabBadge::Dot
    } else {
        TabBadge::None
    };
    // The tab shows the start of the root post; the tooltip its whole first lines.
    let tooltip = store.posts.get(root).map_or_else(String::new, |post| {
        let text: String = post
            .message
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let text: String = text.chars().take(TOOLTIP_CHARS).collect();
        format!("Thread: {text}")
    });
    TabSpec {
        title,
        leading: TabLeading::Icon(Icon::MessageChatSquare),
        badge,
        unread: !active && unread,
        pinned: tab.pinned,
        typing: false,
        tooltip,
    }
}

/// A split tab's mark: the panes' mentions added up, else a dot for any unread pane.
fn merge_badges(first: TabBadge, second: TabBadge) -> TabBadge {
    match (first, second) {
        (TabBadge::Mentions(first), TabBadge::Mentions(second)) => {
            TabBadge::Mentions(first + second)
        }
        (TabBadge::Mentions(mentions), _) | (_, TabBadge::Mentions(mentions)) => {
            TabBadge::Mentions(mentions)
        }
        (TabBadge::Dot, _) | (_, TabBadge::Dot) => TabBadge::Dot,
        (TabBadge::None, TabBadge::None) => TabBadge::None,
    }
}

/// A thread tab's tooltip shows at most this much of its root post.
const TOOLTIP_CHARS: usize = 160;

/// What to do with a file from the Files tab once it is on disk.
/// The menu a picker chooses for (a message attachment's `select` of users or channels).
#[derive(Clone)]
struct Picker {
    view: ViewHandle<ChannelView>,
    post: mm_model::PostId,
    action: String,
    cookie: String,
}

/// The picker's dialog: its callback id (never sent) and its one field.
const PICKER_CALLBACK: &str = "matterlite-menu-picker";
const PICKER_FIELD: &str = "selected";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    Open,
    OpenWithApp,
    SaveAs,
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

impl Entity for RootView {
    type Event = ();
}

impl RootView {
    /// The login screen, or the workspace with what is open over it.
    fn render_window(&self, app: &AppContext) -> Box<dyn Element> {
        let session = Session::as_ref(app);
        let (SessionState::Active(active), Some(workspace)) = (session.state(), &self.workspace)
        else {
            let login = ChildView::new(&self.login).finish();
            let buttons = ml_workspace::window_controls::render(
                self.window,
                &self.window_buttons,
                |button, ctx| ctx.dispatch_typed_action(RootAction::Window(button)),
                app,
            );
            return match buttons {
                Some(buttons) => Stack::new()
                    .with_child(login)
                    .with_child(Align::new(buttons).top_right().finish())
                    .finish(),
                None => login,
            };
        };
        let mut stack = Stack::new().with_child(ChildView::new(workspace).finish());
        if self.switcher_open
            && let Some(switcher) = &self.switcher
        {
            stack.add_child(
                Container::new(
                    Align::new(ChildView::new(switcher).finish())
                        .top_center()
                        .finish(),
                )
                .with_padding_top(SWITCHER_TOP)
                .finish(),
            );
        }
        if !self.errors.is_empty() || self.saved.is_some() {
            let mut cards = Flex::column()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::End);
            if let Some(path) = &self.saved {
                cards.add_child(self.render_saved(path, Appearance::as_ref(app)));
            }
            if !self.errors.is_empty() {
                cards.add_child(self.render_errors(Appearance::as_ref(app)));
            }
            // Positioned, so only the card covers what is under it (a full-size container would
            // block the wheel and hover in the whole window while it shows).
            stack.add_positioned_child(
                cards.finish(),
                warpui::elements::OffsetPositioning::offset_from_parent(
                    pathfinder_geometry::vector::vec2f(-20., -90.),
                    warpui::elements::ParentOffsetBounds::ParentByPosition,
                    warpui::elements::ParentAnchor::BottomRight,
                    warpui::elements::ChildAnchor::BottomRight,
                ),
            );
        }
        if let Some(lightbox) = &self.lightbox {
            stack.add_child(self.render_lightbox(lightbox, app));
        }
        if let Some(interactive) = &self.interactive {
            let theme = Appearance::as_ref(app).theme();
            let mut scrim = theme.background().into_solid();
            scrim.a = 140;
            stack.add_child(Rect::new().with_background_color(scrim).finish());
            stack.add_child(Align::new(ChildView::new(interactive).finish()).finish());
        }
        if let Some((schedule, _)) = &self.schedule {
            let theme = Appearance::as_ref(app).theme();
            let mut scrim = theme.background().into_solid();
            scrim.a = 140;
            stack.add_child(Rect::new().with_background_color(scrim).finish());
            stack.add_child(Align::new(ChildView::new(schedule).finish()).finish());
        }
        if let Some(creator) = &self.theme_creator {
            let theme = Appearance::as_ref(app).theme();
            let mut scrim = theme.background().into_solid();
            scrim.a = 140;
            stack.add_child(Rect::new().with_background_color(scrim).finish());
            stack.add_child(Align::new(ChildView::new(creator).finish()).finish());
        }
        if let Some(dialog) = self.render_dialog(active, app) {
            let theme = Appearance::as_ref(app).theme();
            let mut scrim = theme.background().into_solid();
            scrim.a = 140;
            stack.add_child(Rect::new().with_background_color(scrim).finish());
            stack.add_child(Align::new(dialog).finish());
        }
        stack.finish()
    }
}

/// Wheel notches of Ctrl+Wheel zoom one level each; a trackpad's pixels are added up to
/// this before a level changes (as the Calendar does).
const ZOOM_WHEEL_STEP: f32 = 50.;

/// Ctrl+Wheel anywhere in the window zooms the UI (M9 step 1b). Children see the wheel first:
/// the Calendar zooms its own levels with Ctrl+Wheel and keeps it; the lists and editors ignore
/// it, so it comes here.
fn with_zoom_wheel(element: Box<dyn Element>, pending: &Rc<Cell<f32>>) -> Box<dyn Element> {
    let pending = pending.clone();
    warpui::elements::EventHandler::new(element)
        .on_scroll_wheel(move |ctx, _, delta, precise, modifiers| {
            if !modifiers.ctrl || modifiers.alt || modifiers.shift {
                return warpui::elements::DispatchEventResult::PropagateToParent;
            }
            let total = pending.get()
                + if precise {
                    delta.y()
                } else {
                    delta.y().signum() * ZOOM_WHEEL_STEP
                };
            if total.abs() >= ZOOM_WHEEL_STEP {
                pending.set(0.);
                ctx.dispatch_typed_action(RootAction::Zoom(Some(total > 0.)));
            } else {
                pending.set(total);
            }
            warpui::elements::DispatchEventResult::StopPropagation
        })
        .finish()
}

impl View for RootView {
    fn ui_name() -> &'static str {
        "RootView"
    }

    fn keymap_context(&self, app: &AppContext) -> Context {
        let mut context = Self::default_keymap_context();
        if self.dialog.is_some()
            && Session::as_ref(app)
                .active()
                .is_some_and(|active| !active.server_changed && active.notices.is_empty())
        {
            context.set.insert(DIALOG_OPEN);
        } else if self.lightbox.is_some() {
            context.set.insert(LIGHTBOX_OPEN);
        }
        context
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        with_zoom_wheel(self.render_window(app), &self.zoom_wheel)
    }
}

impl TypedActionView for RootView {
    type Action = RootAction;

    fn handle_action(&mut self, action: &RootAction, ctx: &mut ViewContext<Self>) {
        match *action {
            RootAction::StepChat { delta, unread_only } => {
                if let Some(chats) = &self.chats {
                    chats.update(ctx, |chats, ctx| chats.step(delta, unread_only, ctx));
                }
            }
            RootAction::OpenSwitcher => self.open_switcher(ctx),
            RootAction::ShowAccount(number) => self.show_account(number - 1, ctx),
            RootAction::CloseDialog => {
                if Session::as_ref(ctx)
                    .active()
                    .is_some_and(|active| active.logging_out)
                {
                    return;
                }
                self.dialog = None;
                self.focus_after_dialog(ctx);
                ctx.notify();
            }
            RootAction::LogOut { delete_data } => {
                Session::handle(ctx).update(ctx, |session, ctx| session.log_out(delete_data, ctx));
            }
            RootAction::ResolveServerChange(answer) => {
                Session::handle(ctx).update(ctx, |session, ctx| {
                    session.resolve_server_change(answer, ctx)
                });
            }
            RootAction::Zoom(Some(up)) => ml_themes::display::step_zoom(ctx, up),
            RootAction::Zoom(None) => ml_themes::display::reset_zoom(ctx),
            RootAction::ToggleMap => {
                use crate::settings_pages::{Change, SettingKey, apply};
                apply(SettingKey::ShowMap, Change::Toggle, ctx);
            }
            RootAction::Window(button) => match button {
                ml_workspace::WindowButton::Minimize => ctx.minimize_window(),
                ml_workspace::WindowButton::Maximize => ctx.toggle_maximized_window(),
                ml_workspace::WindowButton::Close => ctx.close_window(),
            },
            RootAction::DismissError => {
                self.errors.clear();
                ctx.notify();
            }
            RootAction::ShowSavedInFolder => {
                if let Some(path) = self.saved.take() {
                    ctx.open_file_path_in_explorer(&path);
                }
                ctx.notify();
            }
            RootAction::DismissSaved => {
                self.saved = None;
                ctx.notify();
            }
            RootAction::PauseSync => Session::as_ref(ctx).send(Command::PauseSync),
            RootAction::ResumeSync => Session::as_ref(ctx).send(Command::ResumeSync),
            RootAction::RestoreVersion => {
                if let Some(Dialog::RestoreVersion { post, version, .. }) = self.dialog.take() {
                    Session::as_ref(ctx).send(Command::RestorePostVersion { post, version });
                }
                // Back to the edit history, which shows the restored version.
                match &self.edit_history {
                    Some(history) if history.as_ref(ctx).post().is_some() => ctx.focus(history),
                    _ => self.focus_chat(ctx),
                }
                ctx.notify();
            }
            RootAction::DeleteTheme => {
                if let Some(Dialog::DeleteTheme(kind)) = self.dialog.take() {
                    let result = ml_themes::AppearanceManager::handle(ctx)
                        .update(ctx, |manager, ctx| manager.delete_custom_theme(&kind, ctx));
                    if let Err(error) = result {
                        log::warn!("Couldn't delete the theme {kind}: {error:#}");
                        self.show_error(
                            format!("Couldn't delete the theme {kind}: {error:#}"),
                            ctx,
                        );
                    }
                    self.focus_after_dialog(ctx);
                }
                ctx.notify();
            }
            RootAction::DiscardAndClose => {
                if let Some(Dialog::DiscardEdits { file, tab, .. }) = self.dialog.take() {
                    if let Some(view) = self.file_views.get(&file).cloned() {
                        view.update(ctx, |view, ctx| view.discard(ctx));
                    }
                    // Esc in the right panel's file (FILE-001)
                    if self.panel_file.as_ref().is_some_and(|open| open.id == file) {
                        self.close_thread(ctx);
                        self.focus_chat(ctx);
                    }
                    let found = self
                        .tabs
                        .tabs()
                        .iter()
                        .enumerate()
                        .find_map(|(index, open)| {
                            open.keys()
                                .into_iter()
                                .find(|key| key.file().is_some_and(|open| open.id == file))
                                .map(|key| (index, key.clone(), open.panes.is_some()))
                        });
                    if let Some((index, key, split)) = found {
                        if split && !tab {
                            // Only its pane closes.
                            self.tabs.focus_pane(index, &key);
                            self.tabs.close_pane(index);
                        } else {
                            self.close_tab(index, ctx);
                        }
                        self.after_tabs_change(ctx);
                    }
                }
                ctx.notify();
            }
            RootAction::CloseLightbox => {
                self.lightbox = None;
                self.focus_chat(ctx);
                ctx.notify();
            }
            RootAction::StepImage(delta) => self.step_image(delta, ctx),
            RootAction::OpenFile => {
                if let Some(Dialog::OpenExecutable(path)) = self.dialog.take() {
                    ctx.open_file_path(&path);
                }
                ctx.notify();
            }
            RootAction::DeletePost => {
                if let Some(Dialog::DeletePost { post, .. }) = self.dialog.take() {
                    Session::as_ref(ctx).send(Command::DeletePost(post));
                }
                self.focus_chat(ctx);
                ctx.notify();
            }
            RootAction::DismissNotice => {
                Session::handle(ctx).update(ctx, |session, ctx| session.dismiss_notice(ctx));
            }
        }
    }
}
