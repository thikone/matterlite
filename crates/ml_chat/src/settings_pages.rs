// SPDX-License-Identifier: AGPL-3.0-only

//! What the Settings tab shows (M9 step 1a): its pages, their sections and rows, built from the
//! settings as they are now, and the changes a row's control makes. The view
//! ([`crate::settings_view`]) only draws them.

use ml_workspace::tab_settings::{
    CtrlTabBehavior, NewTabPlacement, TabCloseButtonPosition, TabSettings,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use enum_iterator::Sequence;
use ml_editor::vim_registers::VimSettings;
use ml_editor::{CursorBlink, CursorDisplayType, EditorSettings, SelectionSettings};
use ml_themes::display::{
    BUNDLED_MONOSPACE, BUTTON_TOOLTIP_DELAYS, BUTTON_TOOLTIP_STEP, DEFAULT_ZOOM, DisplaySettings,
    MONOSPACE_SIZES, ZOOM_LEVELS,
};
use ml_themes::{ThemeChooserMode, ThemeKind, ThemeSettings};
use ml_workspace::settings_page::search_terms_match;
use mm_model::ChannelId;
use mm_sync::ChatMode;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity as _};

use crate::Session;
use crate::calendar::{WeekStart, Weekends};
use crate::settings::{
    ChatSettings, CopiedHtmlStyle, CopiedMarkdown, HistorySettings, LlmProtocol, SenseMode,
    SenseSettings,
};

/// The version shown on the About page; the app sets it at start ([`set_app_version`]).
static APP_VERSION: OnceLock<String> = OnceLock::new();

/// Tells the About page which release this is.
pub fn set_app_version(version: &str) {
    let _ = APP_VERSION.set(version.to_owned());
}

/// The installed monospace fonts, once the Settings view has listed them (it takes a moment);
/// until then the font dropdown offers the bundled font and the chosen one.
static SYSTEM_MONOSPACE_FONTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn set_system_monospace_fonts(mut fonts: Vec<String>) {
    fonts.sort_by_key(|name| name.to_lowercase());
    fonts.dedup();
    if let Ok(mut list) = SYSTEM_MONOSPACE_FONTS.lock() {
        *list = fonts;
    }
}

/// The fonts the dropdown offers, by name: the bundled font, the installed monospace fonts,
/// and the chosen one if it is neither (typed into `settings.toml`).
fn monospace_fonts(current: &str) -> Vec<String> {
    let mut fonts = vec![BUNDLED_MONOSPACE.to_owned()];
    if let Ok(list) = SYSTEM_MONOSPACE_FONTS.lock() {
        fonts.extend(
            list.iter()
                .filter(|name| *name != BUNDLED_MONOSPACE)
                .cloned(),
        );
    }
    if !fonts.iter().any(|name| name == current) {
        fonts.insert(1, current.to_owned());
    }
    fonts
}

/// The zoom levels the dropdown offers, with the saved one if it isn't a step.
fn zoom_levels(current: u16) -> Vec<u16> {
    let mut levels = ZOOM_LEVELS.to_vec();
    if !levels.contains(&current) {
        levels.push(current);
        levels.sort_unstable();
    }
    levels
}

/// A page of the Settings tab, in sidebar order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Sequence)]
pub enum SettingsPage {
    Appearance,
    Chats,
    Notifications,
    Window,
    TextEditing,
    Files,
    Shortcuts,
    Sense,
    OfflineSync,
    Storage,
    About,
    /// The Mattermost account's settings (M9 step 3), saved to the server.
    Profile,
    /// M9 step 7d.
    Security,
    Display,
    Sidebar,
    AccountNotifications,
    Advanced,
}

impl SettingsPage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Chats => "Chats",
            Self::Notifications => "Alerts",
            Self::Window => "Window",
            Self::TextEditing => "Text editing",
            Self::Files => "Files",
            Self::Shortcuts => "Keyboard shortcuts",
            Self::Sense => "Sense",
            Self::OfflineSync => "Offline & sync",
            Self::Storage => "Storage",
            Self::About => "About",
            Self::Profile => "Profile",
            Self::Security => "Security",
            Self::Display => "Display",
            Self::Sidebar => "Sidebar",
            Self::AccountNotifications => "Notifications",
            Self::Advanced => "Advanced",
        }
    }

    /// A page of the Mattermost account's settings (under their own heading in the sidebar).
    pub fn is_account(self) -> bool {
        matches!(
            self,
            Self::Profile
                | Self::Security
                | Self::Display
                | Self::Sidebar
                | Self::AccountNotifications
                | Self::Advanced
        )
    }
}

/// One setting on a page; names what a change applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Sequence)]
pub enum SettingKey {
    Theme,
    SyncWithOs,
    Zoom,
    MonospaceFont,
    MonospaceFontSize,
    LightTheme,
    DarkTheme,
    /// The colour editor on the active theme (M9 step 6b).
    EditTheme,
    /// A theme from an image (M9 step 6a).
    CreateTheme,
    /// Save the active theme as YAML (M9 step 6c).
    SaveThemeYaml,
    /// Make the active theme the Mattermost account's (M9 step 6c).
    UploadTheme,
    CursorType,
    CursorBlink,
    MaxOpenTabs,
    // Copying messages (ReportedIssues.md CHAT-002).
    CopiedHtmlStyle,
    CopiedHtmlLinks,
    CopiedMarkdown,
    AwayAfter,
    ButtonTooltipDelay,
    // Tabs (M9 step 8b).
    NewTabPlacement,
    TabCloseButton,
    TabIndicators,
    CtrlTab,
    DesktopNotifications,
    UnreadBadge,
    /// M9 step 7b.
    FlashWindow,
    StartAtLogin,
    StartInTray,
    ShowTrayIcon,
    CloseToTray,
    VimMode,
    VimSystemClipboard,
    VimStatusBar,
    VimEnterSends,
    AutocompleteSymbols,
    MiddleClickPaste,
    LinuxSelectionClipboard,
    // Files (M9 step 7a).
    OpenFilesIn,
    SoftWrap,
    LineNumbers,
    DocumentFontSize,
    DownloadFolder,
    // Profile (M9 step 7c).
    FirstName,
    LastName,
    Nickname,
    Position,
    Username,
    Email,
    ProfilePicture,
    RemovePicture,
    // Security (M9 step 7d).
    SecurityNotice,
    Password,
    Mfa,
    CreateToken,
    /// A personal access token, by its place in the list.
    AccessToken(u8),
    /// A signed-in session, by its place in the list.
    UserSession(u8),
    SenseEnabled,
    NewChats,
    ApplyToAll,
    LlmConsent,
    /// The line above the chats' own modes.
    ChatsHint,
    /// A chat's own mode: the row's place in the list, below [`MAX_CHAT_ROWS`].
    ChatMode(u8),
    ShowMap,
    ShowDividers,
    MapWidth,
    ShowConfidence,
    LanguageModel,
    WeekStart,
    CalendarWeekends,
    Version,
    /// An account page's first line: whose settings these are.
    Account(SettingsPage),
    ThreadedDiscussions,
    Clock,
    TeammateNames,
    LinkPreviews,
    ImagePreviews,
    GroupUnreads,
    DirectMessages,
    CtrlEnter,
    JoinLeave,
    SyncDrafts,
    DesktopLevel,
    ThreadReplies,
    NotificationSound,
    EmailNotifications,
    FirstNameMention,
    UsernameMention,
    ChannelMentions,
    MentionKeywords,
    HighlightKeywords,
    AutoFollowChannelMentions,
    ReplyNotifications,
    AutoReply,
    AutoReplyMessage,
    TestNotification,
    AvailabilityOnPosts,
    QuickReactions,
    EmoticonsAsEmoji,
    AutomaticTimezone,
    ManualTimezone,
    PostFormatting,
    UnreadScrollPosition,
    // Offline & sync (M9 step 4a).
    SyncStatus,
    SyncNow,
    RequestRate,
    SyncHistory,
    ServerRetention,
    SyncBackfill,
    FormerChats,
    FormerChatsDays,
    AutoDownload,
    DownloadLimit,
    AttachmentQuota,
    ExtractText,
    // Storage (M9 step 4c).
    StorageAccount,
    StorageMessages,
    StorageAttachments,
    StorageImages,
    StorageEverything,
    /// A chat in the Storage page's list, by its place.
    ChatStorage(u8),
    /// A stored account that isn't running, by its place.
    OtherAccount(u8),
    DeleteUnused,
}

/// The control at a row's right.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Toggle(bool),
    /// A dropdown of options.
    Choice {
        options: Vec<String>,
        selected: usize,
    },
    /// A number with − and + buttons.
    Number {
        value: usize,
        min: usize,
        max: usize,
        step: usize,
    },
    /// The value as text and a button that acts on it (e.g. the theme and "Choose…").
    Button {
        value: String,
        label: &'static str,
    },
    /// A text field, saved on Enter or when it loses the focus.
    Text {
        value: String,
        placeholder: &'static str,
    },
    /// Text only.
    Info(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: SettingKey,
    pub label: Cow<'static, str>,
    pub description: String,
    pub control: Control,
    pub enabled: bool,
    /// The chat a [`SettingKey::ChatMode`] row sets.
    pub chat: Option<ChannelId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// What a control did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Toggle,
    Choose(usize),
    /// One step down (`false`) or up.
    Step(bool),
    Press,
}

/// What the view has to do after a change it can't make itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Open the theme chooser for this theme.
    ChooseTheme(ThemeChooserMode),
    /// Open the colour editor on the active theme.
    EditTheme,
    /// Open "Create new theme from image" for this theme setting.
    CreateTheme(ThemeChooserMode),
    /// Open the language model's setup.
    SetUpLlm,
    /// Ask before giving every chat the mode for new chats.
    ConfirmApplyToAll,
    /// Ask before doing what this row's button does (Storage's deletions).
    Confirm(SettingKey),
    /// Ask before a smaller history window (option `index`) deletes `messages` cached ones.
    ConfirmPrune { index: usize, messages: usize },
    /// Pick the download folder (M9 step 7b).
    ChooseDownloadFolder,
    /// The form for a new email and the current password (M9 step 7c).
    ChangeEmail,
    /// Pick an image for the profile picture.
    ChooseProfileImage,
    /// The password form (M9 step 7d).
    ChangePassword,
    /// The MFA form: the secret's QR code (asked for) and the code.
    SetUpMfa,
    /// The form for a new token's description.
    CreateToken,
}

/// The settings that match `query` on `page`, by section; all of them for an empty query.
pub fn page_sections(page: SettingsPage, query: &str, app: &AppContext) -> Vec<Section> {
    let sections = build_page(page, app);
    let searching = !query.trim().is_empty();
    sections
        .into_iter()
        .filter_map(|section| {
            let rows: Vec<Row> = section
                .rows
                .into_iter()
                .filter(|row| {
                    !searching || search_terms_match(query, &search_terms(page, section.title, row))
                })
                .collect();
            let rows = number_chat_rows(rows, searching, app);
            (!rows.is_empty()).then_some(Section {
                title: section.title,
                rows,
            })
        })
        .collect()
}

/// How many settings on `page` match `query`.
pub fn match_count(page: SettingsPage, query: &str, app: &AppContext) -> usize {
    if page == SettingsPage::Shortcuts {
        return crate::settings_shortcuts::match_count(query, app);
    }
    page_sections(page, query, app)
        .iter()
        .map(|section| section.rows.len())
        .sum()
}

/// The words a row is found by: its page, section, label, description and options.
fn search_terms(page: SettingsPage, section: &str, row: &Row) -> String {
    if row.chat.is_some() {
        let mode = match &row.control {
            Control::Choice { options, selected } => options.get(*selected).cloned(),
            _ => None,
        };
        return format!("{} {}", row.label, mode.unwrap_or_default());
    }
    let mut terms = format!(
        "{} {} {} {}",
        page.title(),
        section,
        row.label,
        row.description
    );
    match &row.control {
        Control::Choice { options, .. } => {
            for option in options {
                terms.push(' ');
                terms.push_str(option);
            }
        }
        Control::Button { value, .. } | Control::Info(value) | Control::Text { value, .. } => {
            terms.push(' ');
            terms.push_str(value);
        }
        Control::Toggle(_) | Control::Number { .. } => {}
    }
    terms
}

/// The description a setting has in `settings.toml`'s schema, so the page and the file say
/// the same.
pub(crate) fn description(toml_path: &str) -> String {
    let (hierarchy, key) = match toml_path.rsplit_once('.') {
        Some((hierarchy, key)) => (Some(hierarchy), key),
        None => (None, toml_path),
    };
    settings::_inventory::iter::<settings::schema::SettingSchemaEntry>
        .into_iter()
        .find(|entry| entry.storage_key == key && entry.hierarchy == hierarchy)
        .map(|entry| entry.description.to_owned())
        .unwrap_or_default()
}

pub(crate) fn row(key: SettingKey, label: &'static str, toml_path: &str, control: Control) -> Row {
    Row {
        key,
        label: label.into(),
        description: description(toml_path),
        control,
        enabled: true,
        chat: None,
    }
}

pub(crate) fn choice<T: PartialEq>(items: &[(T, &str)], value: &T) -> Control {
    Control::Choice {
        options: items.iter().map(|(_, label)| (*label).to_owned()).collect(),
        selected: items
            .iter()
            .position(|(item, _)| item == value)
            .unwrap_or(0),
    }
}

const CURSOR_TYPES: [(CursorDisplayType, &str); 3] = [
    (CursorDisplayType::Bar, "Bar"),
    (CursorDisplayType::Block, "Block"),
    (CursorDisplayType::Underline, "Underline"),
];
const SENSE_MODES: [(SenseMode, &str); 4] = [
    (SenseMode::Off, "Off"),
    (SenseMode::Words, "Words (no model)"),
    (SenseMode::Embedding, "Embedding (bundled model)"),
    (SenseMode::EmbeddingLlm, "Embedding + language model"),
];
/// The chat modes in [`SENSE_MODES`]' order.
pub const CHAT_MODES: [ChatMode; 4] = [
    ChatMode::Off,
    ChatMode::Words,
    ChatMode::Embedding,
    ChatMode::Llm,
];
/// At most this many chats are listed with their modes.
pub const MAX_CHAT_ROWS: usize = 40;
const WEEK_STARTS: [(WeekStart, &str); 3] = [
    (WeekStart::Monday, "Monday"),
    (WeekStart::Sunday, "Sunday"),
    (WeekStart::Saturday, "Saturday"),
];
const WEEKENDS: [(Weekends, &str); 3] = [
    (Weekends::Auto, "Auto"),
    (Weekends::Wide, "Wide"),
    (Weekends::Narrow, "Narrow"),
];
pub const MAX_OPEN_TABS: (usize, usize) = (1, 50);
/// The idle seconds after which activity is no longer reported (ReportedIssues.md CHAT-001).
pub const AWAY_AFTER_SECS: (usize, usize) = (10, 3600);

/// The idle time after which activity is no longer reported, its setting clamped.
pub fn away_after(app: &AppContext) -> std::time::Duration {
    let secs = *ChatSettings::as_ref(app).away_after_secs.value();
    std::time::Duration::from_secs(secs.clamp(AWAY_AFTER_SECS.0, AWAY_AFTER_SECS.1) as u64)
}

/// The next idle time up or down: by 10 s below a minute, by 30 s up to 5 minutes, then by
/// a minute.
fn away_after_step(secs: usize, up: bool) -> usize {
    let step = |secs: usize| match secs {
        0..60 => 10,
        60..300 => 30,
        _ => 60,
    };
    let secs = secs.clamp(AWAY_AFTER_SECS.0, AWAY_AFTER_SECS.1);
    let next = if up {
        secs + step(secs)
    } else {
        secs.saturating_sub(step(secs - 1))
    };
    next.clamp(AWAY_AFTER_SECS.0, AWAY_AFTER_SECS.1)
}
const NEW_TAB_PLACEMENTS: [(NewTabPlacement, &str); 2] = [
    (NewTabPlacement::AfterCurrentTab, "After the current tab"),
    (NewTabPlacement::AfterAllTabs, "After all tabs"),
];
const CLOSE_BUTTON_SIDES: [(TabCloseButtonPosition, &str); 2] = [
    (TabCloseButtonPosition::Right, "Right"),
    (TabCloseButtonPosition::Left, "Left"),
];
const CTRL_TAB: [(CtrlTabBehavior, &str); 2] = [
    (CtrlTabBehavior::MostRecentTab, "Recent tabs first"),
    (CtrlTabBehavior::NextTab, "Next tab"),
];
const COPIED_HTML_STYLES: [(CopiedHtmlStyle, &str); 2] = [
    (CopiedHtmlStyle::Plain, "Plain tags"),
    (CopiedHtmlStyle::Styled, "Tags with light styles"),
];
const COPIED_HTML_LINKS: [(bool, &str); 2] = [(false, "Plain text"), (true, "Links")];
const COPIED_MARKDOWN: [(CopiedMarkdown, &str); 2] = [
    (CopiedMarkdown::AsTyped, "As typed"),
    (CopiedMarkdown::Rewritten, "Written again"),
];
pub const MAP_WIDTH: (usize, usize, usize) = (48, 160, 8);

fn build_page(page: SettingsPage, app: &AppContext) -> Vec<Section> {
    match page {
        SettingsPage::Appearance => appearance_page(app),
        SettingsPage::Chats => {
            let chats = ChatSettings::as_ref(app);
            let tabs = TabSettings::as_ref(app);
            vec![
                Section {
                    title: "Tabs",
                    rows: vec![
                        row(
                            SettingKey::MaxOpenTabs,
                            "Open chat tabs",
                            "chats.max_open_tabs",
                            Control::Number {
                                value: *chats.max_open_tabs.value(),
                                min: MAX_OPEN_TABS.0,
                                max: MAX_OPEN_TABS.1,
                                step: 1,
                            },
                        ),
                        row(
                            SettingKey::NewTabPlacement,
                            "New tabs",
                            "tabs.new_tab_placement",
                            choice(&NEW_TAB_PLACEMENTS, tabs.new_tab_placement.value()),
                        ),
                        row(
                            SettingKey::TabCloseButton,
                            "Close button",
                            "tabs.close_button_position",
                            choice(&CLOSE_BUTTON_SIDES, tabs.close_button_position.value()),
                        ),
                        row(
                            SettingKey::TabIndicators,
                            "Unread marks on tabs",
                            "tabs.show_indicators",
                            Control::Toggle(*tabs.show_indicators.value()),
                        ),
                        row(
                            SettingKey::CtrlTab,
                            "Ctrl+Tab",
                            "tabs.ctrl_tab",
                            choice(&CTRL_TAB, tabs.ctrl_tab.value()),
                        ),
                    ],
                },
                Section {
                    title: "Copying messages",
                    rows: vec![
                        row(
                            SettingKey::CopiedHtmlStyle,
                            "Copied HTML",
                            "chats.copy.html_style",
                            choice(&COPIED_HTML_STYLES, chats.copied_html_style.value()),
                        ),
                        row(
                            SettingKey::CopiedHtmlLinks,
                            "Channels and people in copied HTML",
                            "chats.copy.html_links",
                            choice(&COPIED_HTML_LINKS, chats.copied_html_links.value()),
                        ),
                        row(
                            SettingKey::CopiedMarkdown,
                            "Copied Markdown of a whole message",
                            "chats.copy.markdown",
                            choice(&COPIED_MARKDOWN, chats.copied_markdown.value()),
                        ),
                    ],
                },
                Section {
                    title: "Status",
                    rows: vec![row(
                        SettingKey::AwayAfter,
                        "Seconds idle before activity stops",
                        "status.away_after_secs",
                        Control::Number {
                            value: away_after(app).as_secs() as usize,
                            min: AWAY_AFTER_SECS.0,
                            max: AWAY_AFTER_SECS.1,
                            step: 10,
                        },
                    )],
                },
            ]
        }
        SettingsPage::Notifications => {
            let chats = ChatSettings::as_ref(app);
            vec![Section {
                title: "On this computer",
                rows: vec![
                    row(
                        SettingKey::DesktopNotifications,
                        "Desktop notifications",
                        "notifications.desktop",
                        Control::Toggle(*chats.desktop_notifications.value()),
                    ),
                    row(
                        SettingKey::UnreadBadge,
                        "Unread badge",
                        "notifications.unread_badge",
                        Control::Toggle(*chats.unread_badge.value()),
                    ),
                    row(
                        SettingKey::FlashWindow,
                        if cfg!(target_os = "macos") {
                            "Bounce the Dock icon"
                        } else {
                            "Flash the taskbar button"
                        },
                        "notifications.flash_window",
                        Control::Toggle(*chats.flash_window.value()),
                    ),
                ],
            }]
        }
        SettingsPage::Window => {
            let chats = ChatSettings::as_ref(app);
            let tray = *chats.show_tray_icon.value();
            let mut close_to_tray = row(
                SettingKey::CloseToTray,
                "Close to the tray",
                "window.close_to_tray",
                Control::Toggle(*chats.close_to_tray.value()),
            );
            close_to_tray.enabled = tray;
            let at_login = *chats.start_at_login.value();
            let mut start_in_tray = row(
                SettingKey::StartInTray,
                "Start in the tray",
                "window.start_in_tray",
                Control::Toggle(*chats.start_in_tray.value()),
            );
            start_in_tray.enabled = at_login && tray;
            vec![
                Section {
                    title: "Start",
                    rows: vec![
                        row(
                            SettingKey::StartAtLogin,
                            "Start at login",
                            "window.start_at_login",
                            Control::Toggle(at_login),
                        ),
                        start_in_tray,
                    ],
                },
                Section {
                    title: "Tray",
                    rows: vec![
                        row(
                            SettingKey::ShowTrayIcon,
                            "Tray icon",
                            "window.show_tray_icon",
                            Control::Toggle(tray),
                        ),
                        close_to_tray,
                    ],
                },
            ]
        }
        SettingsPage::TextEditing => text_editing_page(app),
        SettingsPage::Files => crate::settings_files::files_page(app),
        // Drawn by `settings_shortcuts`.
        SettingsPage::Shortcuts => Vec::new(),
        SettingsPage::Sense => sense_page(app),
        SettingsPage::OfflineSync => crate::settings_sync::offline_page(app),
        SettingsPage::Storage => crate::settings_storage::storage_page(app),
        SettingsPage::Profile => crate::settings_profile::profile_page(app),
        SettingsPage::Security => crate::settings_security::security_page(app),
        SettingsPage::Display => crate::settings_account::display_page(app),
        SettingsPage::Sidebar => crate::settings_account::sidebar_page(app),
        SettingsPage::AccountNotifications => crate::settings_account::notifications_page(app),
        SettingsPage::Advanced => crate::settings_account::advanced_page(app),
        SettingsPage::About => vec![Section {
            title: "MatterLite",
            rows: vec![Row {
                key: SettingKey::Version,
                label: "Version".into(),
                description: "A native Mattermost client built on Warp's UI framework. Its \
                              Warp-derived code and licences are listed in PROVENANCE.md."
                    .to_owned(),
                control: Control::Info(
                    APP_VERSION
                        .get()
                        .cloned()
                        .unwrap_or_else(|| concat!("v", env!("CARGO_PKG_VERSION")).to_owned()),
                ),
                enabled: true,
                chat: None,
            }],
        }],
    }
}

fn appearance_page(app: &AppContext) -> Vec<Section> {
    let themes = ThemeSettings::as_ref(app);
    let editor = EditorSettings::as_ref(app);
    let zoom = ml_themes::display::zoom_level(app);
    let levels = zoom_levels(zoom);
    let display = DisplaySettings::as_ref(app);
    let font = display.monospace_font_name.value().clone();
    let fonts = monospace_fonts(&font);
    let sync = *themes.use_system_theme.value();
    let mut theme_rows = vec![row(
        SettingKey::SyncWithOs,
        "Sync with the system",
        "appearance.themes.system_theme",
        Control::Toggle(sync),
    )];
    if sync {
        let selected = themes.selected_system_themes.value();
        theme_rows.push(Row {
            key: SettingKey::LightTheme,
            label: "Light theme".into(),
            description: "The theme while the system is in light mode.".to_owned(),
            control: Control::Button {
                value: selected.light.to_string(),
                label: "Choose…",
            },
            enabled: true,
            chat: None,
        });
        theme_rows.push(Row {
            key: SettingKey::DarkTheme,
            label: "Dark theme".into(),
            description: "The theme while the system is in dark mode.".to_owned(),
            control: Control::Button {
                value: selected.dark.to_string(),
                label: "Choose…",
            },
            enabled: true,
            chat: None,
        });
    } else {
        let kind: &ThemeKind = themes.theme_kind.value();
        let description = if *kind == ThemeKind::MattermostAccount {
            "Your Mattermost account's theme, as the webapp shows it; or pick one of \
             MatterLite's themes."
        } else {
            "The color theme."
        };
        theme_rows.insert(
            0,
            Row {
                key: SettingKey::Theme,
                label: "Theme".into(),
                description: description.to_owned(),
                control: Control::Button {
                    value: kind.to_string(),
                    label: "Choose…",
                },
                enabled: true,
                chat: None,
            },
        );
    }
    theme_rows.push(Row {
        key: SettingKey::EditTheme,
        label: "Theme colours".into(),
        description: "Change the theme's colours and chat colours, shown as you change them. \
                      A built-in theme is saved as a copy in the themes folder."
            .to_owned(),
        control: Control::Button {
            value: String::new(),
            label: "Edit colours…",
        },
        enabled: true,
        chat: None,
    });
    theme_rows.push(Row {
        key: SettingKey::CreateTheme,
        label: "Theme from an image".into(),
        description: "Make a theme from an image's colours (PNG or JPEG).".to_owned(),
        control: Control::Button {
            value: String::new(),
            label: "Choose image…",
        },
        enabled: true,
        chat: None,
    });
    theme_rows.extend(crate::settings_themes::rows(app));
    vec![
        Section {
            title: "Themes",
            rows: theme_rows,
        },
        Section {
            title: "Window",
            rows: vec![row(
                SettingKey::Zoom,
                "Zoom",
                "appearance.window.zoom_level",
                Control::Choice {
                    options: levels
                        .iter()
                        .map(|level| {
                            if *level == DEFAULT_ZOOM {
                                format!("{level}% (default)")
                            } else {
                                format!("{level}%")
                            }
                        })
                        .collect(),
                    selected: levels.iter().position(|level| *level == zoom).unwrap_or(0),
                },
            )],
        },
        Section {
            title: "Tooltips",
            rows: vec![row(
                SettingKey::ButtonTooltipDelay,
                "Button tooltip delay (ms)",
                "appearance.tooltips.button_delay_ms",
                Control::Number {
                    value: usize::from(
                        (*display.button_tooltip_delay.value())
                            .clamp(BUTTON_TOOLTIP_DELAYS.0, BUTTON_TOOLTIP_DELAYS.1),
                    ),
                    min: usize::from(BUTTON_TOOLTIP_DELAYS.0),
                    max: usize::from(BUTTON_TOOLTIP_DELAYS.1),
                    step: usize::from(BUTTON_TOOLTIP_STEP),
                },
            )],
        },
        Section {
            title: "Text",
            rows: vec![
                row(
                    SettingKey::MonospaceFont,
                    "Monospace font",
                    "appearance.text.font_name",
                    Control::Choice {
                        options: fonts
                            .iter()
                            .map(|name| {
                                if name == BUNDLED_MONOSPACE {
                                    format!("{name} (bundled)")
                                } else {
                                    name.clone()
                                }
                            })
                            .collect(),
                        selected: fonts.iter().position(|name| *name == font).unwrap_or(0),
                    },
                ),
                row(
                    SettingKey::MonospaceFontSize,
                    "Monospace font size",
                    "appearance.text.font_size",
                    Control::Number {
                        value: usize::from(*display.monospace_font_size.value()),
                        min: usize::from(MONOSPACE_SIZES.0),
                        max: usize::from(MONOSPACE_SIZES.1),
                        step: 1,
                    },
                ),
            ],
        },
        Section {
            title: "Cursor",
            rows: vec![
                row(
                    SettingKey::CursorType,
                    "Cursor type",
                    "appearance.cursor.cursor_display_type",
                    choice(&CURSOR_TYPES, editor.cursor_display_type.value()),
                ),
                row(
                    SettingKey::CursorBlink,
                    "Blinking cursor",
                    "appearance.cursor.cursor_blink",
                    Control::Toggle(*editor.cursor_blink.value() == CursorBlink::Enabled),
                ),
            ],
        },
    ]
}

fn text_editing_page(app: &AppContext) -> Vec<Section> {
    let vim = VimSettings::as_ref(app);
    let editor = EditorSettings::as_ref(app);
    let selection = SelectionSettings::as_ref(app);
    let vim_on = *vim.vim_mode.value();
    let vim_option = |key, label, path, value: bool| {
        let mut row = row(key, label, path, Control::Toggle(value));
        row.enabled = vim_on;
        row
    };
    let mut editing = vec![row(
        SettingKey::AutocompleteSymbols,
        "Close brackets and quotes",
        "text_editing.autocomplete_symbols",
        Control::Toggle(*editor.autocomplete_symbols.value()),
    )];
    if cfg!(target_os = "linux") {
        editing.push(row(
            SettingKey::LinuxSelectionClipboard,
            "Selection clipboard",
            "system.linux_selection_clipboard",
            Control::Toggle(*selection.linux_selection_clipboard.value()),
        ));
    } else {
        editing.push(row(
            SettingKey::MiddleClickPaste,
            "Middle-click pastes",
            "text_editing.middle_click_paste_enabled",
            Control::Toggle(*selection.middle_click_paste_enabled.value()),
        ));
    }
    vec![
        Section {
            title: "Editing",
            rows: editing,
        },
        Section {
            title: "Vim",
            rows: vec![
                row(
                    SettingKey::VimMode,
                    "Vim keys",
                    "text_editing.vim_mode_enabled",
                    Control::Toggle(vim_on),
                ),
                vim_option(
                    SettingKey::VimSystemClipboard,
                    "Unnamed register is the clipboard",
                    "text_editing.vim_unnamed_system_clipboard",
                    *vim.vim_unnamed_system_clipboard.value(),
                ),
                vim_option(
                    SettingKey::VimStatusBar,
                    "Show the Vim mode",
                    "text_editing.vim_status_bar",
                    *vim.vim_status_bar.value(),
                ),
                vim_option(
                    SettingKey::VimEnterSends,
                    "Enter sends in Normal mode",
                    "text_editing.vim_enter_sends_in_normal_mode",
                    *vim.vim_enter_sends_in_normal_mode.value(),
                ),
            ],
        },
    ]
}

fn sense_page(app: &AppContext) -> Vec<Section> {
    let sense = SenseSettings::as_ref(app);
    let history = HistorySettings::as_ref(app);
    let session = app
        .has_singleton_model::<Session>()
        .then(|| Session::as_ref(app))
        .and_then(|session| session.active().map(|active| (session, active)));
    let account = session.map(|(_, active)| {
        format!(
            "@{} on {}",
            active.user.username,
            crate::bookmarks::host(active.server.as_str())
        )
    });
    let enabled = *sense.enabled.value();
    let new_chats = *sense.new_chats.value();
    let mut new_chats_row = row(
        SettingKey::NewChats,
        "Mode for new chats",
        "sense.new_chats",
        choice(&SENSE_MODES, &new_chats),
    );
    new_chats_row.enabled = enabled;
    let default_label = SENSE_MODES
        .iter()
        .find(|(mode, _)| *mode == new_chats)
        .map_or("", |(_, label)| label);
    let apply_all = Row {
        key: SettingKey::ApplyToAll,
        label: "Apply to all chats".into(),
        description: match &account {
            Some(account) => format!(
                "Sets every chat of {account} to the mode for new chats, also the chats set \
                 on their own."
            ),
            None => "Sets every chat of the shown account to the mode for new chats.".to_owned(),
        },
        control: Control::Button {
            value: default_label.to_owned(),
            label: "Apply…",
        },
        enabled: enabled && account.is_some(),
        chat: None,
    };
    let mut sections = vec![Section {
        title: "Analysis",
        rows: vec![
            row(
                SettingKey::SenseEnabled,
                "Topic analysis",
                "sense.enabled",
                Control::Toggle(enabled),
            ),
            new_chats_row,
            apply_all,
        ],
    }];

    // The language model and the shown account's consent.
    let protocol = match sense.llm_protocol.value() {
        LlmProtocol::None => None,
        LlmProtocol::Openai => Some("OpenAI-compatible"),
        LlmProtocol::Anthropic => Some("Anthropic"),
    };
    let model = match protocol {
        None => "None".to_owned(),
        Some(protocol) => {
            let name = sense.llm_model.value();
            let url = sense.llm_url.value();
            let at = if url.is_empty() {
                String::new()
            } else {
                format!(" at {url}")
            };
            format!("{protocol}: {name}{at}")
        }
    };
    let mut llm_rows = vec![Row {
        key: SettingKey::LanguageModel,
        label: "Language model".into(),
        description: "For topic titles, labels and segments. Chat text goes to it only from \
                      chats set to Embedding + language model, and only once you allow it."
            .to_owned(),
        control: Control::Button {
            value: model,
            label: "Set up…",
        },
        enabled: true,
        chat: None,
    }];
    if let Some(setup) = session.and_then(|(session, _)| session.llm()) {
        let host = crate::bookmarks::host(&setup.endpoint.base());
        llm_rows.push(Row {
            key: SettingKey::LlmConsent,
            label: format!("Send chat text to {host}").into(),
            description: format!(
                "Allowed for {} (each account asks once per address). Until then nothing is \
                 sent, whatever the chats' modes.",
                account.as_deref().unwrap_or("the shown account")
            ),
            control: Control::Toggle(setup.consented),
            enabled: true,
            chat: None,
        });
    }
    sections.push(Section {
        title: "Language model",
        rows: llm_rows,
    });

    let map = *sense.show_map.value();
    let mut width = row(
        SettingKey::MapWidth,
        "MapWrap width",
        "sense.map_width",
        Control::Number {
            value: *sense.map_width.value(),
            min: MAP_WIDTH.0,
            max: MAP_WIDTH.1,
            step: MAP_WIDTH.2,
        },
    );
    width.enabled = map;
    let mut confidence = row(
        SettingKey::ShowConfidence,
        "Show confidence",
        "sense.show_confidence",
        Control::Toggle(*sense.show_confidence.value()),
    );
    confidence.enabled = map;
    sections.push(Section {
        title: "In the chat",
        rows: vec![
            row(
                SettingKey::ShowMap,
                "MapWrap",
                "sense.show_map",
                Control::Toggle(map),
            ),
            width,
            confidence,
            row(
                SettingKey::ShowDividers,
                "Topic dividers",
                "sense.show_dividers",
                Control::Toggle(*sense.show_dividers.value()),
            ),
        ],
    });
    sections.push(Section {
        title: "Calendar",
        rows: vec![
            row(
                SettingKey::WeekStart,
                "First day of the week",
                "history.week_start",
                choice(&WEEK_STARTS, history.week_start.value()),
            ),
            row(
                SettingKey::CalendarWeekends,
                "Weekend columns",
                "history.calendar_weekends",
                choice(&WEEKENDS, history.calendar_weekends.value()),
            ),
        ],
    });
    if let Some((session, active)) = session {
        sections.push(Section {
            title: "Chats",
            rows: chat_rows(
                session,
                account.as_deref().unwrap_or_default(),
                enabled,
                app,
            ),
        });
        let _ = active;
    }
    sections
}

/// The chats' own modes: those set differently from the mode for new chats, by name. Every
/// chat is a row (the search box finds them by name); [`page_sections`] keeps the matches.
fn chat_rows(session: &Session, account: &str, enabled: bool, app: &AppContext) -> Vec<Row> {
    let default = SenseSettings::as_ref(app).new_chats.value().chat_mode();
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return Vec::new();
    };
    let mut chats: Vec<(String, ChannelId, ChatMode)> = store
        .channels
        .keys()
        .map(|channel| {
            let name = store
                .channel_name(channel)
                .unwrap_or_else(|| channel.to_string());
            (name, channel.clone(), session.sense_mode(channel, app))
        })
        .collect();
    // A name in more than one team (Town Square) gets its team's.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (name, ..) in &chats {
        *counts.entry(name.clone()).or_default() += 1;
    }
    for (name, channel, _) in &mut chats {
        if counts[name.as_str()] > 1
            && let Some(team) = store
                .channels
                .get(channel)
                .and_then(|info| store.teams.get(&info.team_id))
        {
            name.push_str(&format!(" ({})", team.display_name));
        }
    }
    drop(store);
    chats.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then(a.1.cmp(&b.1))
    });
    let own = chats.iter().filter(|(_, _, mode)| *mode != default).count();
    let mut rows = vec![Row {
        key: SettingKey::ChatsHint,
        label: "Each chat's mode".into(),
        description: format!(
            "Chats of {account} set differently from the mode for new chats are listed here. \
             Type a chat's name in the search box to set any chat. Channel › Info and the \
             History pane's footer set the open chat's."
        ),
        control: Control::Info(format!("{own} of {} chats", chats.len())),
        enabled,
        chat: None,
    }];
    rows.extend(chats.into_iter().map(|(name, channel, mode)| Row {
        key: SettingKey::ChatMode(0),
        label: name.into(),
        description: String::new(),
        control: Control::Choice {
            options: chat_mode_options(),
            selected: CHAT_MODES.iter().position(|m| *m == mode).unwrap_or(0),
        },
        enabled,
        chat: Some(channel),
    }));
    rows
}

/// The chat rows to show, numbered: without a query the chats set on their own; at most
/// [`MAX_CHAT_ROWS`] either way.
fn number_chat_rows(rows: Vec<Row>, searching: bool, app: &AppContext) -> Vec<Row> {
    let default = SenseSettings::as_ref(app).new_chats.value().chat_mode();
    let default_index = CHAT_MODES.iter().position(|m| *m == default);
    let mut slot = 0u8;
    rows.into_iter()
        .filter_map(|mut row| {
            if row.chat.is_none() || !matches!(row.key, SettingKey::ChatMode(_)) {
                return Some(row);
            }
            let own = match &row.control {
                Control::Choice { selected, .. } => Some(*selected) != default_index,
                _ => false,
            };
            if (!searching && !own) || slot as usize >= MAX_CHAT_ROWS {
                return None;
            }
            row.key = SettingKey::ChatMode(slot);
            slot += 1;
            Some(row)
        })
        .collect()
}

/// The chat modes as a dropdown names them, in [`CHAT_MODES`]' order.
pub fn chat_mode_options() -> Vec<String> {
    SENSE_MODES
        .iter()
        .map(|(_, label)| (*label).to_owned())
        .collect()
}

/// Sets a chat's own mode to the `index`th of the dropdown.
pub fn set_chat_mode(channel: &ChannelId, index: usize, app: &mut AppContext) {
    if let Some(mode) = CHAT_MODES.get(index).copied()
        && app.has_singleton_model::<Session>()
    {
        Session::handle(app).update(app, |session, ctx| {
            session.set_sense_mode(channel, mode, ctx)
        });
    }
}

/// Gives every chat of the shown account the mode for new chats.
pub fn apply_to_all_chats(app: &mut AppContext) {
    if app.has_singleton_model::<Session>() {
        Session::handle(app).update(app, |session, ctx| session.apply_sense_default(ctx));
    }
}

/// The next value of a number setting.
fn stepped(value: usize, up: bool, step: usize, (min, max): (usize, usize)) -> usize {
    let value = if up {
        value.saturating_add(step)
    } else {
        value.saturating_sub(step)
    };
    value.clamp(min, max)
}

/// Makes `change` to the setting `key`; returns what the view still has to do.
pub fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> Option<Effect> {
    if let (SettingKey::SyncHistory, Change::Choose(index)) = (key, change)
        && let Some(messages) = crate::settings_sync::history_prunes(index, app)
    {
        return Some(Effect::ConfirmPrune { index, messages });
    }
    if let Some(effect) = crate::settings_storage::apply(key, change, app) {
        return effect;
    }
    if let Some(effect) = crate::settings_themes::apply(key, change, app) {
        return effect;
    }
    if let Some(effect) = crate::settings_files::apply(key, change, app) {
        return effect;
    }
    if crate::settings_profile::is_profile_key(key) {
        return crate::settings_profile::apply(key, change, app);
    }
    if crate::settings_security::is_security_key(key) {
        return crate::settings_security::apply(key, change, app);
    }
    if crate::settings_account::apply(key, change, app)
        || crate::settings_sync::apply(key, change, app)
    {
        return None;
    }
    macro_rules! toggle {
        ($group:ty, $field:ident) => {{
            let handle = <$group>::handle(app);
            let result = handle.update(app, |group, ctx| {
                let value = !*group.$field.value();
                group.$field.set_value(value, ctx)
            });
            log_error(stringify!($field), result);
        }};
    }
    macro_rules! set {
        ($group:ty, $field:ident, $value:expr) => {{
            let value = $value;
            let handle = <$group>::handle(app);
            let result = handle.update(app, |group, ctx| group.$field.set_value(value, ctx));
            log_error(stringify!($field), result);
        }};
    }
    match (key, change) {
        (SettingKey::Theme, Change::Press) => {
            return Some(Effect::ChooseTheme(ThemeChooserMode::SystemAgnostic));
        }
        (SettingKey::LightTheme, Change::Press) => {
            return Some(Effect::ChooseTheme(ThemeChooserMode::SystemLight));
        }
        (SettingKey::DarkTheme, Change::Press) => {
            return Some(Effect::ChooseTheme(ThemeChooserMode::SystemDark));
        }
        (SettingKey::EditTheme, Change::Press) => return Some(Effect::EditTheme),
        (SettingKey::CreateTheme, Change::Press) => {
            return Some(Effect::CreateTheme(ThemeChooserMode::for_active_theme(app)));
        }
        (SettingKey::SyncWithOs, Change::Toggle) => toggle!(ThemeSettings, use_system_theme),
        (SettingKey::CursorType, Change::Choose(index)) => {
            if let Some((value, _)) = CURSOR_TYPES.get(index) {
                set!(EditorSettings, cursor_display_type, *value);
            }
        }
        (SettingKey::Zoom, Change::Choose(index)) => {
            let levels = zoom_levels(ml_themes::display::zoom_level(app));
            if let Some(level) = levels.get(index) {
                ml_themes::display::set_zoom(app, *level);
            }
        }
        (SettingKey::MonospaceFont, Change::Choose(index)) => {
            let current = DisplaySettings::as_ref(app)
                .monospace_font_name
                .value()
                .clone();
            if let Some(name) = monospace_fonts(&current).get(index) {
                set!(DisplaySettings, monospace_font_name, name.clone());
            }
        }
        (SettingKey::MonospaceFontSize, Change::Step(up)) => {
            let value = *DisplaySettings::as_ref(app).monospace_font_size.value();
            let (min, max) = MONOSPACE_SIZES;
            let value = if up {
                value.saturating_add(1)
            } else {
                value.saturating_sub(1)
            };
            set!(DisplaySettings, monospace_font_size, value.clamp(min, max));
        }
        (SettingKey::ButtonTooltipDelay, Change::Step(up)) => {
            let value = *DisplaySettings::as_ref(app).button_tooltip_delay.value();
            let (min, max) = BUTTON_TOOLTIP_DELAYS;
            let value = if up {
                value.saturating_add(BUTTON_TOOLTIP_STEP)
            } else {
                value.saturating_sub(BUTTON_TOOLTIP_STEP)
            };
            set!(DisplaySettings, button_tooltip_delay, value.clamp(min, max));
        }
        (SettingKey::CursorBlink, Change::Toggle) => {
            let blink = *EditorSettings::as_ref(app).cursor_blink.value();
            let value = match blink {
                CursorBlink::Enabled => CursorBlink::Disabled,
                CursorBlink::Disabled => CursorBlink::Enabled,
            };
            set!(EditorSettings, cursor_blink, value);
        }
        (SettingKey::MaxOpenTabs, Change::Step(up)) => {
            let value = *ChatSettings::as_ref(app).max_open_tabs.value();
            set!(
                ChatSettings,
                max_open_tabs,
                stepped(value, up, 1, MAX_OPEN_TABS)
            );
        }
        (SettingKey::CopiedHtmlStyle, Change::Choose(index)) => {
            if let Some((value, _)) = COPIED_HTML_STYLES.get(index) {
                set!(ChatSettings, copied_html_style, *value);
            }
        }
        (SettingKey::CopiedHtmlLinks, Change::Choose(index)) => {
            if let Some((value, _)) = COPIED_HTML_LINKS.get(index) {
                set!(ChatSettings, copied_html_links, *value);
            }
        }
        (SettingKey::CopiedMarkdown, Change::Choose(index)) => {
            if let Some((value, _)) = COPIED_MARKDOWN.get(index) {
                set!(ChatSettings, copied_markdown, *value);
            }
        }
        (SettingKey::AwayAfter, Change::Step(up)) => {
            let secs = *ChatSettings::as_ref(app).away_after_secs.value();
            set!(ChatSettings, away_after_secs, away_after_step(secs, up));
        }
        (SettingKey::NewTabPlacement, Change::Choose(index)) => {
            if let Some((value, _)) = NEW_TAB_PLACEMENTS.get(index) {
                set!(TabSettings, new_tab_placement, *value);
            }
        }
        (SettingKey::TabCloseButton, Change::Choose(index)) => {
            if let Some((value, _)) = CLOSE_BUTTON_SIDES.get(index) {
                set!(TabSettings, close_button_position, *value);
            }
        }
        (SettingKey::TabIndicators, Change::Toggle) => toggle!(TabSettings, show_indicators),
        (SettingKey::CtrlTab, Change::Choose(index)) => {
            if let Some((value, _)) = CTRL_TAB.get(index) {
                set!(TabSettings, ctrl_tab, *value);
            }
        }
        (SettingKey::DesktopNotifications, Change::Toggle) => {
            toggle!(ChatSettings, desktop_notifications)
        }
        (SettingKey::UnreadBadge, Change::Toggle) => toggle!(ChatSettings, unread_badge),
        (SettingKey::FlashWindow, Change::Toggle) => toggle!(ChatSettings, flash_window),
        (SettingKey::StartAtLogin, Change::Toggle) => toggle!(ChatSettings, start_at_login),
        (SettingKey::StartInTray, Change::Toggle) => toggle!(ChatSettings, start_in_tray),
        (SettingKey::ShowTrayIcon, Change::Toggle) => toggle!(ChatSettings, show_tray_icon),
        (SettingKey::CloseToTray, Change::Toggle) => toggle!(ChatSettings, close_to_tray),
        (SettingKey::VimMode, Change::Toggle) => toggle!(VimSettings, vim_mode),
        (SettingKey::VimSystemClipboard, Change::Toggle) => {
            toggle!(VimSettings, vim_unnamed_system_clipboard)
        }
        (SettingKey::VimStatusBar, Change::Toggle) => toggle!(VimSettings, vim_status_bar),
        (SettingKey::VimEnterSends, Change::Toggle) => {
            toggle!(VimSettings, vim_enter_sends_in_normal_mode)
        }
        (SettingKey::AutocompleteSymbols, Change::Toggle) => {
            toggle!(EditorSettings, autocomplete_symbols)
        }
        (SettingKey::MiddleClickPaste, Change::Toggle) => {
            toggle!(SelectionSettings, middle_click_paste_enabled)
        }
        (SettingKey::LinuxSelectionClipboard, Change::Toggle) => {
            toggle!(SelectionSettings, linux_selection_clipboard)
        }
        (SettingKey::SenseEnabled, Change::Toggle) => toggle!(SenseSettings, enabled),
        (SettingKey::NewChats, Change::Choose(index)) => {
            if let Some((value, _)) = SENSE_MODES.get(index) {
                set!(SenseSettings, new_chats, *value);
            }
        }
        (SettingKey::ApplyToAll, Change::Press) => return Some(Effect::ConfirmApplyToAll),
        (SettingKey::LanguageModel, Change::Press) => return Some(Effect::SetUpLlm),
        (SettingKey::LlmConsent, Change::Toggle) => {
            if app.has_singleton_model::<Session>() {
                Session::handle(app).update(app, |session, ctx| {
                    let allowed = session.llm().is_some_and(|setup| setup.consented);
                    session.allow_llm(!allowed, ctx)
                });
            }
        }
        (SettingKey::ShowMap, Change::Toggle) => toggle!(SenseSettings, show_map),
        (SettingKey::ShowDividers, Change::Toggle) => toggle!(SenseSettings, show_dividers),
        (SettingKey::ShowConfidence, Change::Toggle) => toggle!(SenseSettings, show_confidence),
        (SettingKey::MapWidth, Change::Step(up)) => {
            let value = *SenseSettings::as_ref(app).map_width.value();
            set!(
                SenseSettings,
                map_width,
                stepped(value, up, MAP_WIDTH.2, (MAP_WIDTH.0, MAP_WIDTH.1))
            );
        }
        (SettingKey::WeekStart, Change::Choose(index)) => {
            if let Some((value, _)) = WEEK_STARTS.get(index) {
                set!(HistorySettings, week_start, *value);
            }
        }
        (SettingKey::CalendarWeekends, Change::Choose(index)) => {
            if let Some((value, _)) = WEEKENDS.get(index) {
                set!(HistorySettings, calendar_weekends, *value);
            }
        }
        _ => log::warn!("Settings: {key:?} doesn't take {change:?}"),
    }
    None
}

fn log_error(setting: &str, result: anyhow::Result<()>) {
    if let Err(err) = result {
        log::error!("Couldn't save the setting {setting}: {err:#}");
    }
}

#[cfg(test)]
#[path = "settings_pages_tests.rs"]
pub(crate) mod tests;
