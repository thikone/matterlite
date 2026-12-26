// SPDX-License-Identifier: AGPL-3.0-only

//! The tool panel's Channel tab (MatterLite.md §10.6): Info, Members, Pinned and, on a
//! licensed server, Bookmarks for the active chat, following tab switches. Info shows the name, purpose and header and the actions:
//! favourite (moved between sidebar categories as the webapp does), mute, copy link and
//! leave (confirmed inline). Members are loaded when shown, online first. Pinned posts are
//! loaded when shown; a click shows the post in the chat. Bookmarks (M6 step 11) are loaded
//! when shown and kept current by events: a click opens the link or the file; with the
//! channel's bookmark permissions, links are added and edited in a form here, files attached
//! from the system's picker, and a bookmark copied, moved up or down, or deleted (confirmed).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use ml_workspace::keybindings::{self, group};
use ml_workspace::settings_page::{dropdown_button, dropdown_menu, switch, with_dropdown_menu};
use ml_workspace::tooltips::{button_tooltip, component_tooltip, shortcut_tooltip, tooltip_button};
use mm_model::{ChannelId, FileInfo, PostId, TeamId};
use mm_store::{BookmarkAction, StoreDelta};
use mm_sync::{ChatMode, Command};
use ui_components::{Component as _, Options as _, button};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::r#async::Timer;
use warpui::clipboard::ClipboardContent;
use warpui::elements::{
    Border, ClippedScrollStateHandle, ClippedScrollable, Container, CrossAxisAlignment, Empty,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::EditableBinding;
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::ui_components::switch::SwitchStateHandle;
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::bookmarks::{self, Open, RowIcon};
use crate::channel_info::{self, MemberRow};
use crate::chats::{ChannelIcon, Presence};
use crate::chats_view::{channel_icon, fade, icon};
use crate::message::{MessageRenderer, Palette, Target};
use crate::session::{Session, SessionEvent};
use crate::steady_text::steady_text;
use crate::timeline::{ChatLookup, Clock};

const PADDING: f32 = 16.;
/// Pinned posts listed (the server returns them all; a channel rarely has more).
const MAX_PINNED: usize = 200;

/// A button of the Channel page with a shortcut (ReportedIssues.md UI-002); the shortcut does
/// what a click does while the button is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageButton {
    Section(Section),
    Favorite,
    Mute,
    CopyLink,
    Leave,
    AddLink,
    AttachFile,
}

impl PageButton {
    /// Every button, for the shortcuts.
    const ALL: [PageButton; 10] = [
        PageButton::Section(Section::Info),
        PageButton::Section(Section::Members),
        PageButton::Section(Section::Pinned),
        PageButton::Section(Section::Bookmarks),
        PageButton::Favorite,
        PageButton::Mute,
        PageButton::CopyLink,
        PageButton::Leave,
        PageButton::AddLink,
        PageButton::AttachFile,
    ];

    /// The name of the button's shortcut.
    pub fn shortcut(self) -> &'static str {
        match self {
            PageButton::Section(Section::Info) => "channel_page:show_info",
            PageButton::Section(Section::Members) => "channel_page:show_members",
            PageButton::Section(Section::Pinned) => "channel_page:show_pinned",
            PageButton::Section(Section::Bookmarks) => "channel_page:show_bookmarks",
            PageButton::Favorite => "channel_page:favorite",
            PageButton::Mute => "channel_page:mute",
            PageButton::CopyLink => "channel_page:copy_link",
            PageButton::Leave => "channel_page:leave",
            PageButton::AddLink => "channel_page:add_link",
            PageButton::AttachFile => "channel_page:attach_file",
        }
    }

    /// What the shortcut does, for the Shortcuts page and a section tab's tooltip.
    fn description(self) -> String {
        match self {
            PageButton::Section(Section::Info) => "Show the channel's details",
            PageButton::Section(Section::Members) => "Show the channel's members",
            PageButton::Section(Section::Pinned) => "Show the channel's pinned messages",
            PageButton::Section(Section::Bookmarks) => "Show the channel's bookmarks",
            PageButton::Favorite => "Add the channel to Favorites or remove it",
            PageButton::Mute => "Mute or unmute the channel",
            PageButton::CopyLink => "Copy the channel's link",
            PageButton::Leave => "Leave the channel (asks first)",
            PageButton::AddLink => "Add a link to the channel's bookmarks",
            PageButton::AttachFile => "Add a file to the channel's bookmarks",
        }
        .to_owned()
    }

    fn action(self) -> ChannelPaneAction {
        match self {
            PageButton::Section(section) => ChannelPaneAction::Show(section),
            PageButton::Favorite => ChannelPaneAction::ToggleFavorite,
            PageButton::Mute => ChannelPaneAction::ToggleMute,
            PageButton::CopyLink => ChannelPaneAction::CopyLink,
            PageButton::Leave => ChannelPaneAction::Leave,
            PageButton::AddLink => ChannelPaneAction::AddLink,
            PageButton::AttachFile => ChannelPaneAction::AttachFile,
        }
    }

    /// The button's tooltip: `label`, what a click does, with the shortcut's keys.
    fn tooltip(self, app: &AppContext, label: &str) -> button::Tooltip {
        component_tooltip(app, label, Some(self.shortcut()))
    }
}

/// The Channel page's shortcuts, without keys (ReportedIssues.md UI-002).
pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    app.register_editable_bindings(PageButton::ALL.map(|item| {
        EditableBinding::new(
            item.shortcut(),
            keybindings::described(item.description()),
            ChannelPaneAction::Press(item),
        )
        .with_context_predicate(id!("ChannelPane"))
        .with_group(group::TOOL_PANEL)
    }));
}

/// A form button's tooltip: what a click does.
fn plain_tooltip(label: &str) -> button::Tooltip {
    button::Tooltip {
        params: ui_components::tooltip::Params {
            label: label.to_owned().into(),
            options: ui_components::tooltip::Options {
                keyboard_shortcut: None,
            },
        },
        alignment: button::TooltipAlignment::Center,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Info,
    Members,
    Pinned,
    Bookmarks,
}

/// The bookmark form: a new link, or a bookmark's new name (and address, for a link).
#[derive(Clone, Debug, PartialEq)]
enum BookmarkForm {
    Add,
    Edit { id: String, link: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChannelPaneAction {
    Show(Section),
    /// A button with a shortcut, clicked or by its keys: what it does, while it is shown.
    Press(PageButton),
    /// The chat's Sense mode (M9 step 2): its dropdown, and the mode chosen.
    OpenSenseMenu,
    CloseSenseMenu,
    SetSenseMode(ChatMode),
    /// The chat's notification settings (M9 step 3b).
    OpenNotifyMenu,
    CloseNotifyMenu,
    SetNotify(channel_info::ChannelNotifyChange),
    ToggleFavorite,
    ToggleMute,
    CopyLink,
    Leave,
    ConfirmLeave,
    CancelLeave,
    ShowPost(PostId),
    Click(Target),
    AddLink,
    AttachFile,
    EditBookmark(String),
    SaveBookmark,
    CancelBookmarkForm,
    OpenBookmark(String),
    CopyBookmark(String),
    MoveBookmark {
        id: String,
        up: bool,
    },
    DeleteBookmark(String),
    ConfirmDeleteBookmark,
    CancelDeleteBookmark,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelPaneEvent {
    /// Show this post in the chat.
    ShowPost(PostId),
    /// A file bookmark was clicked: open its file.
    OpenFile(Box<FileInfo>),
}

#[derive(Default)]
struct Buttons {
    favorite: button::Button,
    mute: button::Button,
    copy: button::Button,
    leave: button::Button,
    confirm: button::Button,
    cancel: button::Button,
    add_link: button::Button,
    attach: button::Button,
    save_bookmark: button::Button,
    cancel_bookmark: button::Button,
    delete_bookmark: button::Button,
    keep_bookmark: button::Button,
}

pub struct ChannelPane {
    channel: Option<ChannelId>,
    /// The team shown in the Chats tab (for DMs' categories and links).
    team: Option<TeamId>,
    section: Section,
    confirm_leave: bool,
    copied: bool,
    /// Members and pinned posts asked for this session, by chat.
    members_loaded: HashSet<ChannelId>,
    pinned_loaded: HashSet<ChannelId>,
    bookmarks_loaded: HashSet<ChannelId>,
    bookmark_form: Option<BookmarkForm>,
    form_error: Option<&'static str>,
    name_field: ViewHandle<EditorView>,
    url_field: ViewHandle<EditorView>,
    /// The bookmark whose deletion is being confirmed, and the one just copied.
    confirm_delete: Option<String>,
    copied_bookmark: Option<String>,
    /// A file is being uploaded for a bookmark.
    attaching: bool,
    /// Hover states of the bookmark rows and their links, by key.
    bookmark_states: RefCell<HashMap<String, MouseStateHandle>>,
    buttons: Buttons,
    sense_button: MouseStateHandle,
    /// The Sense mode dropdown, while open: its options' states and scroll.
    sense_menu: Option<(Vec<MouseStateHandle>, ClippedScrollStateHandle)>,
    notify_button: MouseStateHandle,
    /// The "Notify me about" dropdown, while open.
    notify_menu: Option<(Vec<MouseStateHandle>, ClippedScrollStateHandle)>,
    notify_switches: [SwitchStateHandle; 4],
    section_mouse_states: Vec<MouseStateHandle>,
    pinned_mouse_states: Vec<MouseStateHandle>,
    scroll_state: ClippedScrollStateHandle,
}

impl ChannelPane {
    /// Shows "Leave …?" in the Info tab (`/leave` in a private channel, as the webapp's
    /// confirmation dialog).
    pub fn ask_leave(&mut self, ctx: &mut ViewContext<Self>) {
        self.confirm_leave = true;
        ctx.notify();
    }
}

impl ChannelPane {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::Changed(deltas) => {
                if deltas
                    .iter()
                    .any(|delta| matches!(delta, StoreDelta::BookmarksChanged(_)))
                {
                    me.attaching = false;
                }
                if deltas.iter().any(|delta| me.affected_by(delta)) {
                    ctx.notify();
                }
            }
            SessionEvent::Reloaded | SessionEvent::SenseModes => ctx.notify(),
            SessionEvent::Error(_) if me.attaching => {
                me.attaching = false;
                ctx.notify();
            }
            _ => {}
        });
        let field = |ctx: &mut ViewContext<Self>| {
            let options = SingleLineEditorOptions {
                text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
                ..Default::default()
            };
            let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
            ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
                EditorEvent::Enter => me.handle_action(&ChannelPaneAction::SaveBookmark, ctx),
                EditorEvent::Escape => {
                    me.handle_action(&ChannelPaneAction::CancelBookmarkForm, ctx)
                }
                _ => {}
            });
            editor
        };
        let name_field = field(ctx);
        let url_field = field(ctx);
        Self {
            channel: None,
            team: None,
            section: Section::Info,
            confirm_leave: false,
            copied: false,
            members_loaded: HashSet::new(),
            pinned_loaded: HashSet::new(),
            bookmarks_loaded: HashSet::new(),
            bookmark_form: None,
            form_error: None,
            name_field,
            url_field,
            confirm_delete: None,
            copied_bookmark: None,
            attaching: false,
            bookmark_states: RefCell::default(),
            buttons: Buttons::default(),
            sense_button: MouseStateHandle::default(),
            sense_menu: None,
            notify_button: MouseStateHandle::default(),
            notify_menu: None,
            notify_switches: Default::default(),
            section_mouse_states: (0..4).map(|_| MouseStateHandle::default()).collect(),
            pinned_mouse_states: (0..MAX_PINNED)
                .map(|_| MouseStateHandle::default())
                .collect(),
            scroll_state: ClippedScrollStateHandle::default(),
        }
    }

    pub fn set_channel(&mut self, channel: Option<ChannelId>, ctx: &mut ViewContext<Self>) {
        if channel != self.channel {
            self.channel = channel;
            self.confirm_leave = false;
            self.sense_menu = None;
            self.notify_menu = None;
            self.copied = false;
            self.bookmark_form = None;
            self.confirm_delete = None;
            self.scroll_state.scroll_to(warpui::units::Pixels::zero());
            self.load_section(ctx);
            ctx.notify();
        }
    }

    pub fn set_team(&mut self, team: Option<TeamId>, ctx: &mut ViewContext<Self>) {
        self.team = team;
        ctx.notify();
    }

    fn affected_by(&self, delta: &StoreDelta) -> bool {
        let Some(channel) = &self.channel else {
            return false;
        };
        match delta {
            StoreDelta::ChannelChanged(changed) | StoreDelta::MemberChanged(changed) => {
                changed == channel
            }
            StoreDelta::CategoriesChanged(_)
            | StoreDelta::StatusChanged(_)
            | StoreDelta::UserChanged(_)
            | StoreDelta::NamesChanged
            | StoreDelta::ConfigChanged => true,
            StoreDelta::PostsChanged(_) | StoreDelta::PostsRemoved(_) => {
                self.section == Section::Pinned
            }
            StoreDelta::BookmarksChanged(changed) => changed == channel,
            StoreDelta::LicenseChanged | StoreDelta::RolesChanged => true,
            // The notification settings depend on threaded discussions.
            StoreDelta::PreferencesChanged | StoreDelta::CrtChanged => true,
            _ => false,
        }
    }

    /// Members and pinned posts are loaded the first time their section shows a chat.
    fn load_section(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let command = match self.section {
            Section::Members if self.members_loaded.insert(channel.clone()) => {
                Command::LoadMembers(channel)
            }
            Section::Pinned if self.pinned_loaded.insert(channel.clone()) => {
                Command::LoadPinned(channel)
            }
            Section::Bookmarks if self.bookmarks_loaded.insert(channel.clone()) => {
                Command::LoadBookmarks(channel)
            }
            _ => return,
        };
        Session::as_ref(ctx).send(command);
    }

    /// Bookmarks are offered on a licensed server only (as the webapp).
    fn bookmarks_enabled(&self, app: &AppContext) -> bool {
        Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok().map(|store| store.bookmarks_enabled()))
            .unwrap_or(false)
    }

    /// The section shown: Bookmarks falls back to Info when the server isn't licensed.
    /// The page's buttons with shortcuts shown now: its sections, then the shown section's.
    pub fn shown_buttons(&self, app: &AppContext) -> Vec<PageButton> {
        let mut shown = vec![
            PageButton::Section(Section::Info),
            PageButton::Section(Section::Members),
            PageButton::Section(Section::Pinned),
        ];
        if self.bookmarks_enabled(app) {
            shown.push(PageButton::Section(Section::Bookmarks));
        }
        let Some(channel) = &self.channel else {
            return shown;
        };
        let Some(store) = Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok())
        else {
            return shown;
        };
        match self.shown_section(app) {
            Section::Info => {
                if channel_info::favorite(&store, channel, self.team.as_ref()).is_some() {
                    shown.push(PageButton::Favorite);
                }
                shown.extend([PageButton::Mute, PageButton::CopyLink]);
                if channel_info::can_leave(&store, channel) && !self.confirm_leave {
                    shown.push(PageButton::Leave);
                }
            }
            Section::Bookmarks => {
                let can_add = store.bookmark_permission(channel, BookmarkAction::Add)
                    && store
                        .bookmarks
                        .get(channel)
                        .is_none_or(|list| bookmarks::has_room(list));
                if can_add && self.bookmark_form.is_none() {
                    shown.extend([PageButton::AddLink, PageButton::AttachFile]);
                }
            }
            Section::Members | Section::Pinned => {}
        }
        shown
    }

    fn shown_section(&self, app: &AppContext) -> Section {
        if self.section == Section::Bookmarks && !self.bookmarks_enabled(app) {
            Section::Info
        } else {
            self.section
        }
    }

    fn render_sections(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let shown = self.shown_section(app);
        let bookmarks = self.bookmarks_enabled(app);
        let theme = appearance.theme();
        let text = theme.main_text_color(theme.background()).into_solid();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let accent = theme.accent().into_solid();
        let mut row = Flex::row().with_spacing(4.);
        for (index, (section, label)) in [
            (Section::Info, "Info"),
            (Section::Members, "Members"),
            (Section::Pinned, "Pinned"),
            (Section::Bookmarks, "Bookmarks"),
        ]
        .into_iter()
        .enumerate()
        {
            if section == Section::Bookmarks && !bookmarks {
                continue;
            }
            let active = section == shown;
            let item = PageButton::Section(section);
            let tip = shortcut_tooltip(app, &item.description(), item.shortcut());
            let state = self.section_mouse_states[index].clone();
            let button = tooltip_button(state, tip, ButtonTooltipPosition::Below, move |over| {
                // As wide bold as not, so the tabs don't move when one becomes active.
                let mut container = Container::new(steady_text(
                    label,
                    font,
                    size,
                    if active { text } else { fade(text, 0.7) },
                    if active { Weight::Bold } else { Weight::Normal },
                    Weight::Bold,
                ))
                .with_horizontal_padding(8.)
                .with_vertical_padding(6.);
                if active {
                    container = container.with_border(Border::bottom(2.).with_border_color(accent));
                } else if over {
                    container = container.with_background_color(fade(text, 0.06));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(ChannelPaneAction::Press(item)))
            .finish();
            row.add_child(button);
        }
        Container::new(row.finish())
            .with_horizontal_padding(PADDING - 8.)
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }

    fn button(
        &self,
        button: &button::Button,
        label: String,
        primary: bool,
        action: ChannelPaneAction,
        tooltip: button::Tooltip,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme: &dyn button::Theme = if primary {
            &button::themes::Primary
        } else {
            &button::themes::Secondary
        };
        button.render(
            appearance,
            button::Params {
                content: button::Content::Label(label.into()),
                theme,
                options: button::Options {
                    on_click: Some(Box::new(move |ctx, _, _| {
                        ctx.dispatch_typed_action(action.clone())
                    })),
                    tooltip: Some(tooltip),
                    ..button::Options::default(appearance)
                },
            },
        )
    }

    fn render_info(&self, channel: &ChannelId, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let session = Session::as_ref(app);
        let Some(store) = session.store().and_then(|store| store.read().ok()) else {
            return Empty::new().finish();
        };
        let Some(info) = store.channels.get(channel) else {
            return Empty::new().finish();
        };
        let name = store
            .channel_name(channel)
            .unwrap_or_else(|| info.display_name.clone());
        let lookup = ChatLookup::new(&store, channel, self.team.as_ref());
        let renderer = MessageRenderer {
            palette: &palette,
            custom_emoji: &Default::default(),
            on_click: click_handler(),
            muted: false,
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.);
        let chat = appearance.theme().chat();
        column.add_child(
            Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(channel_icon(
                    crate::chats::channel_icon(&store, channel),
                    palette.text,
                    &chat,
                    palette.font,
                ))
                .with_child(
                    Shrinkable::new(
                        1.,
                        Text::new(name.clone(), palette.font, palette.size + 3.)
                            .with_color(palette.text)
                            .with_style(Properties::default().weight(Weight::Bold))
                            .finish(),
                    )
                    .finish(),
                )
                .finish(),
        );
        let mut field = |label: &str, value: &str| {
            if value.trim().is_empty() {
                return;
            }
            let doc = mm_render::render(value, &lookup.context());
            column.add_child(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(4.)
                    .with_child(
                        Text::new_inline(label.to_owned(), palette.font, palette.size - 2.)
                            .with_color(palette.muted)
                            .with_style(Properties::default().weight(Weight::Bold))
                            .finish(),
                    )
                    .with_child(renderer.render(&doc))
                    .finish(),
            );
        };
        field("PURPOSE", &info.purpose);
        field("HEADER", &info.header);
        if let Some(stats) = store.channel_stats.get(channel) {
            let mut counts = format!(
                "{} member{}",
                stats.member_count,
                if stats.member_count == 1 { "" } else { "s" }
            );
            if stats.pinnedpost_count > 0 {
                counts.push_str(&format!(" · {} pinned", stats.pinnedpost_count));
            }
            column.add_child(
                Text::new_inline(counts, palette.font, palette.size - 1.)
                    .with_color(palette.muted)
                    .finish(),
            );
        }

        // The chat's Sense mode (M9 step 2).
        let mode = session.sense_mode(channel, app);
        let options = crate::settings_pages::chat_mode_options();
        let selected = crate::settings_pages::CHAT_MODES
            .iter()
            .position(|m| *m == mode)
            .unwrap_or(0);
        let enabled = Session::sense_enabled(app);
        let button = dropdown_button(
            appearance,
            &self.sense_button,
            &options[selected],
            self.sense_menu.is_some(),
            enabled,
            ChannelPaneAction::OpenSenseMenu,
        );
        let control = match &self.sense_menu {
            Some((states, scroll)) => with_dropdown_menu(
                button,
                dropdown_menu(
                    appearance,
                    &options,
                    selected,
                    states,
                    scroll,
                    |index| {
                        ChannelPaneAction::SetSenseMode(crate::settings_pages::CHAT_MODES[index])
                    },
                    (ChannelPaneAction::CloseSenseMenu, &self.sense_button),
                ),
            ),
            None => button,
        };
        column.add_child(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(4.)
                .with_child(
                    Text::new_inline("SENSE".to_owned(), palette.font, palette.size - 2.)
                        .with_color(palette.muted)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                )
                // In a row: the button keeps its own width.
                .with_child(Flex::row().with_child(control).finish())
                .with_child(
                    Text::new(
                        if enabled {
                            "How this chat is analysed into topics. The language model gets \
                             its text only once you allow its address."
                        } else {
                            "Sense is off (Settings › Sense)."
                        }
                        .to_owned(),
                        palette.font,
                        palette.size - 2.,
                    )
                    .with_color(palette.muted)
                    .finish(),
                )
                .finish(),
        );

        if let Some(notify) = channel_info::channel_notify(&store, channel) {
            column.add_child(self.render_notify(&notify, store.crt_enabled(), appearance));
        }

        let mut actions = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.);
        if let Some(favorite) = channel_info::favorite(&store, channel, self.team.as_ref()) {
            let label = if favorite.is_favorite {
                "Remove from Favorites"
            } else {
                "Add to Favorites"
            };
            let tip = if favorite.is_favorite {
                "Remove the channel from Favorites"
            } else {
                "Add the channel to Favorites, at the top of the chat list"
            };
            actions.add_child(self.button(
                &self.buttons.favorite,
                label.to_owned(),
                false,
                ChannelPaneAction::Press(PageButton::Favorite),
                PageButton::Favorite.tooltip(app, tip),
                appearance,
            ));
        }
        let muted = channel_info::is_muted(&store, channel);
        let tip = if muted {
            "Unmute the channel"
        } else {
            "Mute the channel: no notifications from it"
        };
        actions.add_child(self.button(
            &self.buttons.mute,
            if muted { "Unmute" } else { "Mute" }.to_owned(),
            false,
            ChannelPaneAction::Press(PageButton::Mute),
            PageButton::Mute.tooltip(app, tip),
            appearance,
        ));
        actions.add_child(
            self.button(
                &self.buttons.copy,
                if self.copied {
                    "Link copied"
                } else {
                    "Copy link"
                }
                .to_owned(),
                false,
                ChannelPaneAction::Press(PageButton::CopyLink),
                PageButton::CopyLink.tooltip(app, "Copy the channel's link"),
                appearance,
            ),
        );
        if channel_info::can_leave(&store, channel) {
            if self.confirm_leave {
                actions.add_child(
                    Text::new(format!("Leave {name}?"), palette.font, palette.size)
                        .with_color(palette.text)
                        .finish(),
                );
                actions.add_child(
                    Flex::row()
                        .with_spacing(8.)
                        .with_child(self.button(
                            &self.buttons.cancel,
                            "Cancel".to_owned(),
                            false,
                            ChannelPaneAction::CancelLeave,
                            component_tooltip(app, "Stay in the channel", None),
                            appearance,
                        ))
                        .with_child(self.button(
                            &self.buttons.confirm,
                            "Leave".to_owned(),
                            true,
                            ChannelPaneAction::ConfirmLeave,
                            component_tooltip(app, "Leave the channel now", None),
                            appearance,
                        ))
                        .finish(),
                );
            } else {
                actions.add_child(self.button(
                    &self.buttons.leave,
                    "Leave channel".to_owned(),
                    false,
                    ChannelPaneAction::Press(PageButton::Leave),
                    PageButton::Leave.tooltip(app, "Leave the channel (asks first)"),
                    appearance,
                ));
            }
        }
        column.add_child(actions.finish());
        column.finish()
    }

    /// The chat's notification settings, as the webapp's channel notification dialog has
    /// them: what notifies, thread replies, channel-wide mentions, the sound and following
    /// every thread. Muted, only the mentions setting applies.
    fn render_notify(
        &self,
        notify: &channel_info::ChannelNotify,
        crt: bool,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        use channel_info::{ChannelNotifyChange, DESKTOP_LEVELS};
        let palette = Palette::of(appearance);
        let options: Vec<String> = DESKTOP_LEVELS
            .iter()
            .map(|(value, label)| {
                if *value == notify.my_desktop {
                    format!("{label} (default)")
                } else {
                    (*label).to_owned()
                }
            })
            .collect();
        let selected = DESKTOP_LEVELS
            .iter()
            .position(|(value, _)| *value == notify.desktop)
            .unwrap_or(1);
        let enabled = !notify.muted;
        // The button names the level; the list marks my own with "(default)".
        let button = dropdown_button(
            appearance,
            &self.notify_button,
            DESKTOP_LEVELS[selected].1,
            self.notify_menu.is_some(),
            enabled,
            ChannelPaneAction::OpenNotifyMenu,
        );
        let control = match &self.notify_menu {
            Some((states, scroll)) => with_dropdown_menu(
                button,
                dropdown_menu(
                    appearance,
                    &options,
                    selected,
                    states,
                    scroll,
                    |index| {
                        ChannelPaneAction::SetNotify(ChannelNotifyChange::Desktop(
                            DESKTOP_LEVELS[index].0,
                        ))
                    },
                    (ChannelPaneAction::CloseNotifyMenu, &self.notify_button),
                ),
            ),
            None => button,
        };
        let small = |text: &str| {
            Text::new(text.to_owned(), palette.font, palette.size - 2.)
                .with_color(palette.muted)
                .finish()
        };
        let toggle = |index: usize, label: &str, on: bool, enabled: bool, change| {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(
                    Expanded::new(
                        1.,
                        Text::new(label.to_owned(), palette.font, palette.size - 1.)
                            .with_color(if enabled { palette.text } else { palette.muted })
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(switch(
                    appearance,
                    &self.notify_switches[index],
                    on,
                    enabled,
                    ChannelPaneAction::SetNotify(change),
                ))
                .finish()
        };
        let mut block = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.)
            .with_child(
                Text::new_inline("NOTIFICATIONS".to_owned(), palette.font, palette.size - 2.)
                    .with_color(palette.muted)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .with_child(small("Notify me about"))
            // In a row: the button keeps its own width.
            .with_child(Flex::row().with_child(control).finish());
        if crt && notify.desktop == "mention" {
            block.add_child(toggle(
                0,
                "Replies to threads I follow",
                notify.thread_replies,
                enabled,
                ChannelNotifyChange::ThreadReplies,
            ));
        }
        block.add_child(toggle(
            1,
            "Ignore @channel, @here and @all",
            notify.ignore_channel_mentions,
            true,
            ChannelNotifyChange::IgnoreChannelMentions,
        ));
        block.add_child(toggle(
            2,
            "Notification sound",
            notify.sound,
            enabled && notify.desktop != "none",
            ChannelNotifyChange::Sound,
        ));
        if crt {
            block.add_child(toggle(
                3,
                "Follow all threads in this channel",
                notify.follow_all_threads,
                enabled,
                ChannelNotifyChange::FollowAllThreads,
            ));
        }
        if notify.muted {
            block.add_child(small(
                "This channel is muted: only mentions show a badge, and nothing notifies.",
            ));
        }
        block.finish()
    }

    fn render_members(&self, channel: &ChannelId, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let chat = appearance.theme().chat();
        let Some(store) = Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok())
        else {
            return Empty::new().finish();
        };
        let Some(rows) = channel_info::members(&store, channel) else {
            return muted_line("Loading members…", &palette);
        };
        let total = store
            .channel_stats
            .get(channel)
            .map_or(rows.len() as i64, |stats| stats.member_count);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.);
        column.add_child(
            Text::new_inline(
                format!("{total} member{}", if total == 1 { "" } else { "s" }),
                palette.font,
                palette.size - 1.,
            )
            .with_color(palette.muted)
            .finish(),
        );
        for row in &rows {
            column.add_child(member_row(row, &palette, &chat));
        }
        if (rows.len() as i64) < total {
            column.add_child(muted_line(
                &format!("and {} more", total - rows.len() as i64),
                &palette,
            ));
        }
        column.finish()
    }

    fn render_pinned(&self, channel: &ChannelId, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let session = Session::as_ref(app);
        let Some(store) = session.store().and_then(|store| store.read().ok()) else {
            return Empty::new().finish();
        };
        let posts = store.pinned_posts(channel);
        if posts.is_empty() {
            return muted_line(
                if store.pinned.contains_key(channel) {
                    "No pinned messages yet. Pin important messages from the chat."
                } else {
                    "Loading pinned messages…"
                },
                &palette,
            );
        }
        let lookup = ChatLookup::new(&store, channel, self.team.as_ref());
        let clock = Clock::of(&store);
        let text = palette.text;
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.);
        for (index, post) in posts.iter().enumerate() {
            let Some(mouse_state) = self.pinned_mouse_states.get(index) else {
                break;
            };
            let author = crate::timeline::author(&store, post);
            let date = clock.zone.local(post.create_at);
            let when = format!("{} {}", date.format("%b %-d"), clock.time(post.create_at));
            let doc = Rc::new(mm_render::render_post(post, &lookup.context()));
            let palette = palette.clone();
            let id = post.id.clone();
            let card = Hoverable::new(mouse_state.clone(), move |state| {
                let renderer = MessageRenderer {
                    palette: &palette,
                    custom_emoji: &Default::default(),
                    on_click: click_handler(),
                    muted: false,
                };
                let mut container = Container::new(
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_spacing(4.)
                        .with_child(
                            Flex::row()
                                .with_spacing(8.)
                                .with_child(
                                    Text::new_inline(
                                        author.name.clone(),
                                        palette.font,
                                        palette.size - 1.,
                                    )
                                    .with_color(palette.text)
                                    .with_style(Properties::default().weight(Weight::Bold))
                                    .finish(),
                                )
                                .with_child(
                                    Text::new_inline(when.clone(), palette.font, palette.size - 2.)
                                        .with_color(palette.muted)
                                        .finish(),
                                )
                                .finish(),
                        )
                        .with_child(renderer.render(&doc))
                        .finish(),
                )
                .with_uniform_padding(10.)
                .with_border(Border::all(1.).with_border_color(palette.border))
                .with_corner_radius(warpui::elements::CornerRadius::with_all(
                    warpui::elements::Radius::Pixels(6.),
                ));
                if state.is_hovered() {
                    container = container.with_background_color(fade(text, 0.04));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ChannelPaneAction::ShowPost(id.clone()))
            })
            .finish();
            column.add_child(card);
        }
        column.finish()
    }
}

impl ChannelPane {
    fn state(&self, key: &str) -> MouseStateHandle {
        self.bookmark_states
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    fn render_bookmarks(&self, channel: &ChannelId, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let Some(store) = Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok())
        else {
            return Empty::new().finish();
        };
        let list = store.bookmarks.get(channel);
        let can_add = store.bookmark_permission(channel, BookmarkAction::Add)
            && list.is_none_or(|list| bookmarks::has_room(list));
        let can_edit = store.bookmark_permission(channel, BookmarkAction::Edit);
        let can_delete = store.bookmark_permission(channel, BookmarkAction::Delete);
        let can_order = store.bookmark_permission(channel, BookmarkAction::Order);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(10.);
        if can_add && self.bookmark_form.is_none() {
            let attach = if self.attaching {
                "Uploading…"
            } else {
                "Attach a file"
            };
            column.add_child(
                Flex::row()
                    .with_spacing(8.)
                    .with_child(self.button(
                        &self.buttons.add_link,
                        "Add a link".into(),
                        false,
                        ChannelPaneAction::Press(PageButton::AddLink),
                        PageButton::AddLink.tooltip(app, "Add a link to the bookmarks"),
                        appearance,
                    ))
                    .with_child(self.button(
                        &self.buttons.attach,
                        attach.into(),
                        false,
                        ChannelPaneAction::Press(PageButton::AttachFile),
                        PageButton::AttachFile.tooltip(app, "Add a file to the bookmarks"),
                        appearance,
                    ))
                    .finish(),
            );
        }
        if let Some(form) = &self.bookmark_form {
            column.add_child(self.render_bookmark_form(form, &palette, appearance));
        }
        let Some(list) = list else {
            column.add_child(muted_line("Loading bookmarks…", &palette));
            return column.finish();
        };
        if list.is_empty() {
            column.add_child(muted_line(
                if can_add {
                    "No bookmarks yet. Add the links and files this chat uses often."
                } else {
                    "No bookmarks yet."
                },
                &palette,
            ));
            return column.finish();
        }
        let rows = bookmarks::rows(list);
        let last = rows.len() - 1;
        for (index, row) in rows.into_iter().enumerate() {
            if self.confirm_delete.as_deref() == Some(row.id.as_str()) {
                column.add_child(self.render_delete_confirm(&row.name, &palette, appearance));
                continue;
            }
            let mut links: Vec<(&'static str, String, ChannelPaneAction)> = vec![(
                "copy",
                if self.copied_bookmark.as_deref() == Some(row.id.as_str()) {
                    "Copied".to_owned()
                } else {
                    "Copy".to_owned()
                },
                ChannelPaneAction::CopyBookmark(row.id.clone()),
            )];
            if can_edit {
                links.push((
                    "edit",
                    "Edit".into(),
                    ChannelPaneAction::EditBookmark(row.id.clone()),
                ));
            }
            if can_order && index > 0 {
                let id = row.id.clone();
                links.push((
                    "up",
                    "↑".into(),
                    ChannelPaneAction::MoveBookmark { id, up: true },
                ));
            }
            if can_order && index < last {
                let id = row.id.clone();
                links.push((
                    "down",
                    "↓".into(),
                    ChannelPaneAction::MoveBookmark { id, up: false },
                ));
            }
            if can_delete {
                links.push((
                    "delete",
                    "Delete".into(),
                    ChannelPaneAction::DeleteBookmark(row.id.clone()),
                ));
            }
            let links: Vec<Box<dyn Element>> = links
                .into_iter()
                .map(|(key, label, action)| {
                    let (font, size, link, text) =
                        (palette.font, palette.size - 2., palette.link, palette.text);
                    let tip = match key {
                        "copy" => "Copy the bookmark's link",
                        "edit" => "Change the bookmark's name or address",
                        "up" => "Move the bookmark up",
                        "down" => "Move the bookmark down",
                        _ => "Delete the bookmark (asks first)",
                    };
                    let tip = button_tooltip(appearance, tip, None);
                    tooltip_button(
                        self.state(&format!("{}:{key}", row.id)),
                        tip,
                        ButtonTooltipPosition::Above,
                        move |over| {
                            Text::new_inline(label.clone(), font, size)
                                .with_color(if over { text } else { link })
                                .finish()
                        },
                    )
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                    .finish()
                })
                .collect();
            let glyph = bookmark_glyph(&row.icon, &palette);
            let openable = row.open != Open::Nothing;
            let id = row.id.clone();
            let palette = palette.clone();
            let card = Hoverable::new(self.state(&row.id), move |state| {
                let name_color = if openable {
                    palette.text
                } else {
                    palette.muted
                };
                let mut line = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(8.)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(glyph)
                    .with_child(
                        Shrinkable::new(
                            1.,
                            Flex::column()
                                .with_child(
                                    Text::new_inline(
                                        row.name.clone(),
                                        palette.font,
                                        palette.size - 1.,
                                    )
                                    .with_color(name_color)
                                    .with_clip(warpui::text_layout::ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .with_child(
                                    Text::new_inline(
                                        row.detail.clone(),
                                        palette.font,
                                        palette.size - 3.,
                                    )
                                    .with_color(palette.muted)
                                    .with_clip(warpui::text_layout::ClipConfig::ellipsis())
                                    .finish(),
                                )
                                .finish(),
                        )
                        .finish(),
                    );
                if state.is_hovered() {
                    let mut actions = Flex::row().with_spacing(8.);
                    for link in links {
                        actions.add_child(link);
                    }
                    line.add_child(actions.finish());
                }
                let mut container = Container::new(line.finish())
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(6.)
                    .with_corner_radius(warpui::elements::CornerRadius::with_all(
                        warpui::elements::Radius::Pixels(6.),
                    ));
                if state.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            });
            // A click on Copy, Edit, ↑, ↓ or Delete is theirs alone: without deferring, it
            // also opened the bookmark (the link in the browser, the file in a tab).
            let card = if openable {
                card.with_cursor(Cursor::PointingHand)
                    .with_defer_events_to_children()
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(ChannelPaneAction::OpenBookmark(id.clone()))
                    })
            } else {
                card
            };
            column.add_child(card.finish());
        }
        column.finish()
    }

    fn render_delete_confirm(
        &self,
        name: &str,
        palette: &Palette,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        Flex::column()
            .with_spacing(6.)
            .with_child(
                Text::new(
                    format!("Delete the bookmark “{name}”?"),
                    palette.font,
                    palette.size - 1.,
                )
                .with_color(palette.text)
                .finish(),
            )
            .with_child(
                Flex::row()
                    .with_spacing(8.)
                    .with_child(self.button(
                        &self.buttons.delete_bookmark,
                        "Delete".into(),
                        true,
                        ChannelPaneAction::ConfirmDeleteBookmark,
                        plain_tooltip("Delete the bookmark"),
                        appearance,
                    ))
                    .with_child(self.button(
                        &self.buttons.keep_bookmark,
                        "Cancel".into(),
                        false,
                        ChannelPaneAction::CancelDeleteBookmark,
                        plain_tooltip("Keep the bookmark"),
                        appearance,
                    ))
                    .finish(),
            )
            .finish()
    }

    fn render_bookmark_form(
        &self,
        form: &BookmarkForm,
        palette: &Palette,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let link = matches!(
            form,
            BookmarkForm::Add | BookmarkForm::Edit { link: true, .. }
        );
        let label = |text: &str| {
            Text::new_inline(text.to_owned(), palette.font, palette.size - 2.)
                .with_color(palette.muted)
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish()
        };
        let input = |editor: &ViewHandle<EditorView>| {
            Container::new(warpui::elements::ChildView::new(editor).finish())
                .with_horizontal_padding(8.)
                .with_vertical_padding(5.)
                .with_border(Border::all(1.).with_border_color(palette.border))
                .with_corner_radius(warpui::elements::CornerRadius::with_all(
                    warpui::elements::Radius::Pixels(4.),
                ))
                .finish()
        };
        let title = match form {
            BookmarkForm::Add => "Add a link",
            BookmarkForm::Edit { .. } => "Edit the bookmark",
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.)
            .with_child(
                Text::new_inline(title, palette.font, palette.size)
                    .with_color(palette.text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            );
        if link {
            column.add_child(label("Link"));
            column.add_child(input(&self.url_field));
        }
        column.add_child(label("Name"));
        column.add_child(input(&self.name_field));
        if let Some(error) = self.form_error {
            column.add_child(
                Text::new(error.to_owned(), palette.font, palette.size - 2.)
                    .with_color(warpui::color::ColorU::new(0xd2, 0x4b, 0x4e, 255))
                    .finish(),
            );
        }
        column.add_child(
            Container::new(
                Flex::row()
                    .with_spacing(8.)
                    .with_child(self.button(
                        &self.buttons.save_bookmark,
                        "Save".into(),
                        true,
                        ChannelPaneAction::SaveBookmark,
                        plain_tooltip("Save the bookmark"),
                        appearance,
                    ))
                    .with_child(self.button(
                        &self.buttons.cancel_bookmark,
                        "Cancel".into(),
                        false,
                        ChannelPaneAction::CancelBookmarkForm,
                        plain_tooltip("Close the form without saving"),
                        appearance,
                    ))
                    .finish(),
            )
            .with_margin_top(6.)
            .finish(),
        );
        Container::new(column.finish())
            .with_uniform_padding(10.)
            .with_border(Border::all(1.).with_border_color(palette.border))
            .with_corner_radius(warpui::elements::CornerRadius::with_all(
                warpui::elements::Radius::Pixels(6.),
            ))
            .finish()
    }

    fn bookmark(&self, id: &str, app: &AppContext) -> Option<mm_model::ChannelBookmark> {
        let channel = self.channel.as_ref()?;
        let store = Session::as_ref(app).store()?.read().ok()?;
        store
            .bookmarks
            .get(channel)?
            .iter()
            .find(|bookmark| bookmark.id == id)
            .cloned()
    }

    fn set_field(editor: &ViewHandle<EditorView>, text: &str, ctx: &mut ViewContext<Self>) {
        let text = text.to_owned();
        editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&text, ctx)
        });
    }

    fn handle_bookmark_action(
        &mut self,
        channel: ChannelId,
        action: &ChannelPaneAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            ChannelPaneAction::AddLink => {
                self.bookmark_form = Some(BookmarkForm::Add);
                self.form_error = None;
                Self::set_field(&self.url_field, "", ctx);
                Self::set_field(&self.name_field, "", ctx);
                ctx.focus(&self.url_field);
            }
            ChannelPaneAction::AttachFile => {
                if self.attaching {
                    return;
                }
                let config = warpui::platform::file_picker::FilePickerConfiguration::new();
                ctx.open_file_picker(
                    move |result, ctx| {
                        let Some(path) = result.ok().and_then(|paths| paths.into_iter().next())
                        else {
                            return;
                        };
                        if let Some(me) = ctx.handle().upgrade(ctx) {
                            me.update(ctx, |me, ctx| {
                                me.attaching = true;
                                Session::as_ref(ctx).send(Command::AddFileBookmark {
                                    channel,
                                    path: std::path::PathBuf::from(path),
                                });
                                ctx.notify();
                            });
                        }
                    },
                    config,
                );
            }
            ChannelPaneAction::EditBookmark(id) => {
                let Some(bookmark) = self.bookmark(id, ctx) else {
                    return;
                };
                let link = bookmark.url().is_some();
                self.bookmark_form = Some(BookmarkForm::Edit {
                    id: id.clone(),
                    link,
                });
                self.form_error = None;
                Self::set_field(&self.url_field, bookmark.url().unwrap_or_default(), ctx);
                Self::set_field(&self.name_field, &bookmark.display_name, ctx);
                ctx.focus(&self.name_field);
            }
            ChannelPaneAction::SaveBookmark => self.save_bookmark(channel, ctx),
            ChannelPaneAction::CancelBookmarkForm => {
                self.bookmark_form = None;
                self.form_error = None;
            }
            ChannelPaneAction::OpenBookmark(id) => {
                let Some(bookmark) = self.bookmark(id, ctx) else {
                    return;
                };
                match bookmarks::rows(std::slice::from_ref(&bookmark))
                    .pop()
                    .map(|row| row.open)
                {
                    Some(Open::Url(url)) => ctx.open_url(&url),
                    Some(Open::File(info)) => ctx.emit(ChannelPaneEvent::OpenFile(info)),
                    _ => {}
                }
            }
            ChannelPaneAction::CopyBookmark(id) => {
                let server = Session::as_ref(ctx)
                    .active()
                    .map(|active| active.server.as_str().to_owned())
                    .unwrap_or_default();
                let Some(text) = self
                    .bookmark(id, ctx)
                    .and_then(|bookmark| bookmarks::copy_text(&bookmark, &server))
                else {
                    return;
                };
                ctx.clipboard().write(ClipboardContent::plain_text(text));
                self.copied_bookmark = Some(id.clone());
                let _ = ctx.spawn(
                    async { Timer::after(Duration::from_secs(2)).await },
                    |me, _, ctx| {
                        me.copied_bookmark = None;
                        ctx.notify();
                    },
                );
            }
            ChannelPaneAction::MoveBookmark { id, up } => {
                let index = Session::as_ref(ctx).store().and_then(|store| {
                    let store = store.read().ok()?;
                    store
                        .bookmarks
                        .get(&channel)?
                        .iter()
                        .position(|bookmark| bookmark.id == *id)
                });
                let order = match (index, up) {
                    (Some(index), true) => index.checked_sub(1),
                    (Some(index), false) => Some(index + 1),
                    (None, _) => None,
                };
                if let Some(order) = order {
                    Session::as_ref(ctx).send(Command::MoveBookmark {
                        channel,
                        id: id.clone(),
                        order: order as i64,
                    });
                }
            }
            ChannelPaneAction::DeleteBookmark(id) => self.confirm_delete = Some(id.clone()),
            ChannelPaneAction::CancelDeleteBookmark => self.confirm_delete = None,
            ChannelPaneAction::ConfirmDeleteBookmark => {
                if let Some(id) = self.confirm_delete.take() {
                    Session::as_ref(ctx).send(Command::DeleteBookmark { channel, id });
                }
            }
            _ => {}
        }
    }

    /// "Save" in the form: checks the address and name, then adds or changes the bookmark.
    fn save_bookmark(&mut self, channel: ChannelId, ctx: &mut ViewContext<Self>) {
        let Some(form) = self.bookmark_form.clone() else {
            return;
        };
        let link = matches!(
            form,
            BookmarkForm::Add | BookmarkForm::Edit { link: true, .. }
        );
        let url = if link {
            match bookmarks::check_url(&self.url_field.as_ref(ctx).buffer_text(ctx)) {
                Ok(url) => Some(url),
                Err(error) => {
                    self.form_error = Some(error);
                    return;
                }
            }
        } else {
            None
        };
        let typed = self.name_field.as_ref(ctx).buffer_text(ctx);
        // A new link without a name is named after its site.
        let typed = match (&form, &url) {
            (BookmarkForm::Add, Some(url)) if typed.trim().is_empty() => bookmarks::host(url),
            _ => typed,
        };
        let name = match bookmarks::check_name(&typed) {
            Ok(name) => name,
            Err(error) => {
                self.form_error = Some(error);
                return;
            }
        };
        let command = match form {
            BookmarkForm::Add => Command::AddLinkBookmark {
                channel,
                name,
                url: url.unwrap_or_default(),
                emoji: String::new(),
            },
            BookmarkForm::Edit { id, .. } => {
                let emoji = self
                    .bookmark(&id, ctx)
                    .map(|bookmark| bookmark.emoji)
                    .unwrap_or_default();
                Command::EditBookmark {
                    channel,
                    id,
                    name,
                    url,
                    emoji,
                }
            }
        };
        Session::as_ref(ctx).send(command);
        self.bookmark_form = None;
        self.form_error = None;
    }
}

/// A bookmark's icon: its emoji, its file's kind, or a link.
fn bookmark_glyph(row_icon: &RowIcon, palette: &Palette) -> Box<dyn Element> {
    let link = || icon(Icon::LinkExternal, palette.muted, 14.);
    match row_icon {
        RowIcon::Emoji(name) => mm_emoji::by_name(name)
            .and_then(|emoji| {
                crate::message::emoji_image(
                    &mm_render::EmojiRef::System {
                        name: name.clone(),
                        image: emoji.image(),
                    },
                    &Default::default(),
                )
            })
            .map(|image| {
                warpui::elements::ConstrainedBox::new(image)
                    .with_width(16.)
                    .with_height(16.)
                    .finish()
            })
            .unwrap_or_else(link),
        RowIcon::File(kind) => icon(crate::file_cards::kind_icon(*kind), palette.muted, 16.),
        RowIcon::Link => link(),
    }
}

fn click_handler() -> crate::message::OnClick {
    Rc::new(|target, ctx| ctx.dispatch_typed_action(ChannelPaneAction::Click(target)))
}

fn muted_line(text: &str, palette: &Palette) -> Box<dyn Element> {
    Text::new(text.to_owned(), palette.font, palette.size - 1.)
        .with_color(palette.muted)
        .finish()
}

fn member_row(
    row: &MemberRow,
    palette: &Palette,
    chat: &ml_themes::ChatColors,
) -> Box<dyn Element> {
    let mut name = row.name.clone();
    if row.me {
        name.push_str(" (you)");
    }
    let mut line = Flex::row()
        .with_spacing(8.)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(channel_icon(
            ChannelIcon::Direct(row.presence),
            palette.muted,
            chat,
            palette.font,
        ))
        .with_child(
            Text::new_inline(name, palette.font, palette.size - 1.)
                .with_color(if row.presence == Presence::Offline {
                    fade(palette.text, 0.75)
                } else {
                    palette.text
                })
                .finish(),
        );
    if row.username != row.name {
        line.add_child(
            Shrinkable::new(
                1.,
                Text::new_inline(
                    format!("@{}", row.username),
                    palette.font,
                    palette.size - 2.,
                )
                .with_color(palette.muted)
                .finish(),
            )
            .finish(),
        );
    }
    line.finish()
}

impl Entity for ChannelPane {
    type Event = ChannelPaneEvent;
}

impl View for ChannelPane {
    fn ui_name() -> &'static str {
        "ChannelPane"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let body = match &self.channel {
            None => muted_line("Open a chat to see its details.", &Palette::of(appearance)),
            Some(channel) => match self.shown_section(app) {
                Section::Info => self.render_info(channel, app),
                Section::Members => self.render_members(channel, app),
                Section::Pinned => self.render_pinned(channel, app),
                Section::Bookmarks => self.render_bookmarks(channel, app),
            },
        };
        let text = theme.main_text_color(theme.background()).into_solid();
        let scrollable = ClippedScrollable::vertical(
            self.scroll_state.clone(),
            Container::new(body).with_uniform_padding(PADDING).finish(),
            warpui::elements::ScrollbarWidth::Auto,
            fade(text, 0.25).into(),
            fade(text, 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish();
        Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_sections(app))
            .with_child(Shrinkable::new(1., scrollable).finish())
            .finish()
    }
}

impl TypedActionView for ChannelPane {
    type Action = ChannelPaneAction;

    fn handle_action(&mut self, action: &ChannelPaneAction, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let session = Session::as_ref(ctx);
        match action {
            ChannelPaneAction::OpenNotifyMenu => {
                let states = channel_info::DESKTOP_LEVELS
                    .iter()
                    .map(|_| MouseStateHandle::default())
                    .collect();
                self.notify_menu = Some((states, ClippedScrollStateHandle::default()));
                ctx.notify();
            }
            ChannelPaneAction::CloseNotifyMenu => {
                self.notify_menu = None;
                ctx.notify();
            }
            ChannelPaneAction::SetNotify(change) => {
                self.notify_menu = None;
                let props = session
                    .store()
                    .and_then(|store| store.read().ok())
                    .and_then(|store| channel_info::channel_notify(&store, &channel))
                    .map(|current| channel_info::channel_notify_props(&current, *change));
                if let Some(props) = props {
                    session.send(Command::SetChannelNotifyProps {
                        channel: channel.clone(),
                        props,
                    });
                }
                ctx.notify();
            }
            ChannelPaneAction::OpenSenseMenu => {
                let states = crate::settings_pages::CHAT_MODES
                    .iter()
                    .map(|_| MouseStateHandle::default())
                    .collect();
                self.sense_menu = Some((states, ClippedScrollStateHandle::default()));
                ctx.notify();
            }
            ChannelPaneAction::CloseSenseMenu => {
                self.sense_menu = None;
                ctx.notify();
            }
            ChannelPaneAction::SetSenseMode(mode) => {
                self.sense_menu = None;
                let mode = *mode;
                Session::handle(ctx).update(ctx, |session, ctx| {
                    session.set_sense_mode(&channel, mode, ctx)
                });
                ctx.notify();
            }
            ChannelPaneAction::Press(item) => {
                if self.shown_buttons(ctx).contains(item) {
                    self.handle_action(&item.action(), ctx);
                }
            }
            ChannelPaneAction::Show(section) => {
                self.section = *section;
                self.scroll_state.scroll_to(warpui::units::Pixels::zero());
                self.load_section(ctx);
            }
            ChannelPaneAction::ToggleFavorite => {
                let favorite = session.store().and_then(|store| {
                    channel_info::favorite(&*store.read().ok()?, &channel, self.team.as_ref())
                });
                if let Some(favorite) = favorite {
                    session.send(Command::MoveToCategory {
                        team: favorite.team,
                        channel,
                        category: favorite.target,
                    });
                }
            }
            ChannelPaneAction::ToggleMute => {
                let muted = session
                    .store()
                    .and_then(|store| {
                        store
                            .read()
                            .ok()
                            .map(|store| channel_info::is_muted(&store, &channel))
                    })
                    .unwrap_or(false);
                session.send(Command::SetMuted {
                    channel,
                    muted: !muted,
                });
            }
            ChannelPaneAction::CopyLink => {
                let server = session
                    .active()
                    .map(|active| active.server.as_str().to_owned())
                    .unwrap_or_default();
                let link = session.store().and_then(|store| {
                    channel_info::link(&*store.read().ok()?, &channel, self.team.as_ref(), &server)
                });
                if let Some(link) = link {
                    ctx.clipboard().write(ClipboardContent::plain_text(link));
                    self.copied = true;
                    let _ = ctx.spawn(
                        async { Timer::after(Duration::from_secs(2)).await },
                        |me, _, ctx| {
                            me.copied = false;
                            ctx.notify();
                        },
                    );
                }
            }
            ChannelPaneAction::Leave => self.ask_leave(ctx),
            ChannelPaneAction::CancelLeave => self.confirm_leave = false,
            ChannelPaneAction::ConfirmLeave => {
                self.confirm_leave = false;
                session.send(Command::LeaveChannel(channel));
            }
            ChannelPaneAction::ShowPost(post) => ctx.emit(ChannelPaneEvent::ShowPost(post.clone())),
            ChannelPaneAction::Click(Target::Url(url)) => ctx.open_url(url),
            ChannelPaneAction::Click(_) => {}
            _ => self.handle_bookmark_action(channel, action, ctx),
        }
        ctx.notify();
    }
}
