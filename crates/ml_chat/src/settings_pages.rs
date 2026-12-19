// SPDX-License-Identifier: AGPL-3.0-only

//! What the Settings tab shows (M9 step 1a): its pages, their sections and rows, built from the
//! settings as they are now, and the changes a row's control makes. The view
//! ([`crate::settings_view`]) only draws them.

use std::sync::{Mutex, OnceLock};

use enum_iterator::Sequence;
use ml_editor::vim_registers::VimSettings;
use ml_editor::{CursorBlink, CursorDisplayType, EditorSettings, SelectionSettings};
use ml_themes::display::{
    BUNDLED_MONOSPACE, DEFAULT_ZOOM, DisplaySettings, MONOSPACE_SIZES, ZOOM_LEVELS,
};
use ml_themes::{ThemeChooserMode, ThemeKind, ThemeSettings};
use ml_workspace::settings_page::search_terms_match;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity as _};

use crate::calendar::{WeekStart, Weekends};
use crate::settings::{ChatSettings, HistorySettings, LlmProtocol, SenseMethod, SenseSettings};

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
    Sense,
    About,
}

impl SettingsPage {
    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Chats => "Chats",
            Self::Notifications => "Notifications",
            Self::Window => "Window",
            Self::TextEditing => "Text editing",
            Self::Sense => "Sense",
            Self::About => "About",
        }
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
    CursorType,
    CursorBlink,
    MaxOpenTabs,
    DesktopNotifications,
    UnreadBadge,
    ShowTrayIcon,
    CloseToTray,
    VimMode,
    VimSystemClipboard,
    VimStatusBar,
    VimEnterSends,
    AutocompleteSymbols,
    MiddleClickPaste,
    LinuxSelectionClipboard,
    SenseMethod,
    ShowMap,
    ShowDividers,
    MapWidth,
    ShowConfidence,
    LanguageModel,
    WeekStart,
    CalendarWeekends,
    Version,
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
    /// Text only.
    Info(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: SettingKey,
    pub label: &'static str,
    pub description: String,
    pub control: Control,
    pub enabled: bool,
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
}

/// The settings that match `query` on `page`, by section; all of them for an empty query.
pub fn page_sections(page: SettingsPage, query: &str, app: &AppContext) -> Vec<Section> {
    let sections = build_page(page, app);
    if query.trim().is_empty() {
        return sections;
    }
    sections
        .into_iter()
        .filter_map(|section| {
            let rows: Vec<Row> = section
                .rows
                .into_iter()
                .filter(|row| search_terms_match(query, &search_terms(page, section.title, row)))
                .collect();
            (!rows.is_empty()).then_some(Section {
                title: section.title,
                rows,
            })
        })
        .collect()
}

/// How many settings on `page` match `query`.
pub fn match_count(page: SettingsPage, query: &str, app: &AppContext) -> usize {
    page_sections(page, query, app)
        .iter()
        .map(|section| section.rows.len())
        .sum()
}

/// The words a row is found by: its page, section, label, description and options.
fn search_terms(page: SettingsPage, section: &str, row: &Row) -> String {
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
        Control::Button { value, .. } | Control::Info(value) => {
            terms.push(' ');
            terms.push_str(value);
        }
        Control::Toggle(_) | Control::Number { .. } => {}
    }
    terms
}

/// The description a setting has in `settings.toml`'s schema, so the page and the file say
/// the same.
fn description(toml_path: &str) -> String {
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

fn row(key: SettingKey, label: &'static str, toml_path: &str, control: Control) -> Row {
    Row {
        key,
        label,
        description: description(toml_path),
        control,
        enabled: true,
    }
}

fn choice<T: PartialEq>(items: &[(T, &str)], value: &T) -> Control {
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
const SENSE_METHODS: [(SenseMethod, &str); 2] = [
    (SenseMethod::Embedding, "Embedding (bundled model)"),
    (SenseMethod::Words, "Words (no model)"),
];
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
pub const MAP_WIDTH: (usize, usize, usize) = (48, 160, 8);

fn build_page(page: SettingsPage, app: &AppContext) -> Vec<Section> {
    match page {
        SettingsPage::Appearance => appearance_page(app),
        SettingsPage::Chats => {
            let chats = ChatSettings::as_ref(app);
            vec![Section {
                title: "Tabs",
                rows: vec![row(
                    SettingKey::MaxOpenTabs,
                    "Open chat tabs",
                    "chats.max_open_tabs",
                    Control::Number {
                        value: *chats.max_open_tabs.value(),
                        min: MAX_OPEN_TABS.0,
                        max: MAX_OPEN_TABS.1,
                        step: 1,
                    },
                )],
            }]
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
            vec![Section {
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
            }]
        }
        SettingsPage::TextEditing => text_editing_page(app),
        SettingsPage::Sense => sense_page(app),
        SettingsPage::About => vec![Section {
            title: "MatterLite",
            rows: vec![Row {
                key: SettingKey::Version,
                label: "Version",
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
            label: "Light theme",
            description: "The theme while the system is in light mode.".to_owned(),
            control: Control::Button {
                value: selected.light.to_string(),
                label: "Choose…",
            },
            enabled: true,
        });
        theme_rows.push(Row {
            key: SettingKey::DarkTheme,
            label: "Dark theme",
            description: "The theme while the system is in dark mode.".to_owned(),
            control: Control::Button {
                value: selected.dark.to_string(),
                label: "Choose…",
            },
            enabled: true,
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
                label: "Theme",
                description: description.to_owned(),
                control: Control::Button {
                    value: kind.to_string(),
                    label: "Choose…",
                },
                enabled: true,
            },
        );
    }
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
    vec![
        Section {
            title: "Analysis",
            rows: vec![
                row(
                    SettingKey::SenseMethod,
                    "Method",
                    "sense.method",
                    choice(&SENSE_METHODS, sense.method.value()),
                ),
                Row {
                    key: SettingKey::LanguageModel,
                    label: "Language model",
                    description: "Set it from the History pane's footer (Language model…). \
                                  Chat text is sent only after you allow it."
                        .to_owned(),
                    control: Control::Info(model),
                    enabled: true,
                },
            ],
        },
        Section {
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
        },
        Section {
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
        },
    ]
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
        (SettingKey::DesktopNotifications, Change::Toggle) => {
            toggle!(ChatSettings, desktop_notifications)
        }
        (SettingKey::UnreadBadge, Change::Toggle) => toggle!(ChatSettings, unread_badge),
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
        (SettingKey::SenseMethod, Change::Choose(index)) => {
            if let Some((value, _)) = SENSE_METHODS.get(index) {
                set!(SenseSettings, method, *value);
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
