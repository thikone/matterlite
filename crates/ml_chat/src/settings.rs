// SPDX-License-Identifier: AGPL-3.0-only

//! Chat settings in `settings.toml` (`[chats]`).

use settings::SupportedPlatforms;
use settings::macros::define_settings_group;

use crate::tabs::DEFAULT_MAX_TABS;

/// Where a file from a chat opens (`files.open_in`, MatterLite.md §14.2; Warp's
/// `EditorLayout`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Where a file from a chat opens.",
    rename_all = "snake_case"
)]
pub enum OpenFilesIn {
    /// A tab of its own.
    #[default]
    NewTab,
    /// The right panel, beside the chat.
    RightPanel,
    /// A split pane beside the chat, in its tab (M9 step 9b).
    SplitPane,
}

/// How a message's copied HTML is written (`chats.copy.html_style`, ReportedIssues.md CHAT-002).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "How a message's copied HTML is written.",
    rename_all = "snake_case"
)]
pub enum CopiedHtmlStyle {
    /// Tags only: what it is pasted into styles it.
    #[default]
    Plain,
    /// Tags with a few inline styles: table borders, a bar beside quotes, a background behind
    /// code.
    Styled,
}

/// What Copy Markdown takes of a whole message (`chats.copy.markdown`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "What Copy Markdown takes of a whole message.",
    rename_all = "snake_case"
)]
pub enum CopiedMarkdown {
    /// The message as its author typed it.
    #[default]
    AsTyped,
    /// Markdown written from what is shown, as a selected part always is.
    Rewritten,
}

define_settings_group!(ChatSettings, settings: [
    open_files_in: OpenFilesInSetting {
        type: OpenFilesIn,
        default: OpenFilesIn::NewTab,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "files.open_in",
        description: "Where text, code, Markdown and notebook files from chats open: a tab of their own, the right panel beside the chat, or a split pane beside the chat in its tab.",
    },
    max_open_tabs: MaxOpenTabs {
        type: usize,
        default: DEFAULT_MAX_TABS,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "chats.max_open_tabs",
        description: "How many unpinned chat tabs stay open; opening another closes the least recently used one.",
    },
    copied_html_style: CopiedHtmlStyleSetting {
        type: CopiedHtmlStyle,
        default: CopiedHtmlStyle::Plain,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "chats.copy.html_style",
        description: "How a message's copied HTML is written: with tags only, so what you paste it into styles it, or with a few styles of its own (table borders, a bar beside quotes, a background behind code).",
    },
    copied_markdown: CopiedMarkdownSetting {
        type: CopiedMarkdown,
        default: CopiedMarkdown::AsTyped,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "chats.copy.markdown",
        description: "What Copy Markdown takes of a whole message: the message as its author typed it, or Markdown written again from what is shown. A selected part is always written again.",
    },
    copied_html_links: CopiedHtmlLinks {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "chats.copy.html_links",
        description: "In a message's copied HTML, write ~channels and @mentions of people as links to the channel and to the direct chat on the server, instead of as their text.",
    },
    away_after_secs: AwayAfterSecs {
        type: usize,
        default: 60,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "status.away_after_secs",
        description: "Seconds without input on the computer after which MatterLite stops telling your servers you're active (10 to 3600). They set you Away after their own timeout; your first input after that sets you Online again.",
    },
    desktop_notifications: DesktopNotifications {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "notifications.desktop",
        description: "Show desktop notifications for new messages, as the server's notification preferences decide them.",
    },
    unread_badge: UnreadBadge {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "notifications.unread_badge",
        description: "Mark the taskbar button (Windows) or the dock icon (macOS) with the mention count, or a dot for unread messages.",
    },
    flash_window: FlashWindow {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "notifications.flash_window",
        description: "With each desktop notification, flash MatterLite's taskbar button until you switch to it (Windows, Linux), or bounce its Dock icon (macOS).",
    },
    start_at_login: StartAtLogin {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "window.start_at_login",
        description: "Start MatterLite when you sign in to the computer.",
    },
    start_in_tray: StartInTray {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "window.start_in_tray",
        description: "When MatterLite starts at sign-in, keep its window closed in the tray. Only while the tray icon is shown.",
    },
    show_tray_icon: ShowTrayIcon {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "window.show_tray_icon",
        description: "Show MatterLite's icon in the system tray (the menu bar on macOS), with its unread mark and a menu to open or quit.",
    },
    close_to_tray: CloseToTray {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "window.close_to_tray",
        description: "Closing the window keeps MatterLite running in the tray instead of quitting. Only while the tray icon is shown.",
    },
]);

/// Sense settings (`[sense]`, MatterLite-Sense.md §14).
pub mod sense {
    use serde::{Deserialize, Serialize};
    use settings::SupportedPlatforms;
    use settings::macros::define_settings_group;

    /// How a chat is analysed (`sense.new_chats`, M9 step 2; MatterLite-Sense.md §8).
    #[derive(
        Clone,
        Copy,
        Debug,
        Default,
        Eq,
        PartialEq,
        Deserialize,
        Serialize,
        schemars::JsonSchema,
        settings_value::SettingsValue,
    )]
    #[serde(rename_all = "snake_case")]
    #[schemars(description = "How a chat is analysed.", rename_all = "snake_case")]
    pub enum SenseMode {
        /// Not analysed.
        Off,
        /// No model: TF-IDF over the chat's words.
        Words,
        /// The bundled embedding model (words while it is missing).
        #[default]
        Embedding,
        /// The embedding model, and the language model once its endpoint is allowed.
        EmbeddingLlm,
    }

    impl SenseMode {
        pub fn chat_mode(self) -> mm_sync::ChatMode {
            match self {
                SenseMode::Off => mm_sync::ChatMode::Off,
                SenseMode::Words => mm_sync::ChatMode::Words,
                SenseMode::Embedding => mm_sync::ChatMode::Embedding,
                SenseMode::EmbeddingLlm => mm_sync::ChatMode::Llm,
            }
        }
    }

    /// The language model's protocol (`sense.llm_protocol`, MatterLite-Sense.md §10.1).
    #[derive(
        Clone,
        Copy,
        Debug,
        Default,
        Eq,
        PartialEq,
        Deserialize,
        Serialize,
        schemars::JsonSchema,
        settings_value::SettingsValue,
    )]
    #[serde(rename_all = "snake_case")]
    #[schemars(
        description = "The language model's protocol.",
        rename_all = "snake_case"
    )]
    pub enum LlmProtocol {
        /// No language model.
        #[default]
        None,
        /// OpenAI-compatible: LM Studio, Ollama, llama.cpp server, vLLM, cloud services.
        Openai,
        /// Anthropic's Messages API.
        Anthropic,
    }

    /// A language-model task (`sense.llm_tasks`, MatterLite-Sense.md §8).
    #[derive(
        Clone,
        Copy,
        Debug,
        Eq,
        PartialEq,
        Deserialize,
        Serialize,
        schemars::JsonSchema,
        settings_value::SettingsValue,
    )]
    #[serde(rename_all = "snake_case")]
    #[schemars(description = "A language-model task.", rename_all = "snake_case")]
    pub enum LlmTask {
        /// Segment titles and topic names.
        Titles,
        /// Labels of a chat with a label set.
        Labels,
        /// Segmentation and grouping.
        Segments,
    }

    define_settings_group!(SenseSettings, settings: [
        enabled: SenseEnabled {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.enabled",
            description: "Analyse chats into topics. Off: no topics, map strips or topic dividers in any chat; each chat keeps its mode for when it is on again.",
        },
        new_chats: SenseNewChats {
            type: SenseMode,
            default: SenseMode::Embedding,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.new_chats",
            description: "The mode a chat gets when MatterLite first sees it: off, words (no model), embedding (the bundled model) or embedding_llm (also the language model). Chats already seen keep theirs.",
        },
        llm_protocol: SenseLlmProtocol {
            type: LlmProtocol,
            default: LlmProtocol::None,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.llm_protocol",
            description: "A language model for topic titles: none, openai (OpenAI-compatible, e.g. LM Studio) or anthropic. Chat text is sent only after you allow it.",
        },
        llm_url: SenseLlmUrl {
            type: String,
            default: String::new(),
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.llm_url",
            description: "The language model's base URL, e.g. http://localhost:1234/v1; empty for Anthropic's own.",
        },
        llm_model: SenseLlmModel {
            type: String,
            default: String::new(),
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.llm_model",
            description: "The model's name at the endpoint.",
        },
        llm_tasks: SenseLlmTasks {
            type: Vec<LlmTask>,
            default: vec![LlmTask::Titles],
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.llm_tasks",
            description: "What the language model does: titles, labels, segments.",
        },
        show_map: ShowMap {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.show_map",
            description: "MapWrap, the chat's topic map, in place of the timeline's scrollbar.",
        },
        show_dividers: ShowDividers {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.show_dividers",
            description: "Topic divider rows in the chat, above the first message of each topic.",
        },
        map_width: MapWidth {
            type: usize,
            default: 72,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.map_width",
            description: "MapWrap's width in pixels (48 to 160).",
        },
        show_confidence: ShowConfidence {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sense.show_confidence",
            description: "A segment's strip is narrower the less sure the analysis is; off draws every strip full width.",
        },
    ]);
}

pub use sense::{LlmProtocol, LlmTask, SenseMode, SenseSettings};

/// History settings (`[history]`, MatterLite-Calendar.md §14).
pub mod history {
    use settings::SupportedPlatforms;
    use settings::macros::define_settings_group;

    use crate::calendar::{WeekStart, Weekends};

    define_settings_group!(HistorySettings, settings: [
        week_start: HistoryWeekStart {
            type: WeekStart,
            default: WeekStart::Monday,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "history.week_start",
            description: "The Calendar's first day of the week: monday, sunday or saturday.",
        },
        calendar_weekends: CalendarWeekends {
            type: Weekends,
            default: Weekends::Auto,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "history.calendar_weekends",
            description: "The Calendar's Saturday and Sunday columns: auto (narrow unless the rows in view have weekend messages), wide or narrow.",
        },
    ]);
}

pub use history::HistorySettings;

/// Offline & sync settings (`[sync]`, MatterLite.md §8.5; M9 step 4a). Every account's engine
/// follows them, and a change applies at once.
pub mod offline {
    use std::time::Duration;

    use serde::{Deserialize, Serialize};
    use settings::macros::define_settings_group;
    use settings::{Setting as _, SupportedPlatforms};

    macro_rules! setting_enum {
        ($(#[$meta:meta])* $name:ident, $description:literal, { $($(#[$vmeta:meta])* $variant:ident,)* }) => {
            $(#[$meta])*
            #[derive(
                Clone,
                Copy,
                Debug,
                Default,
                Eq,
                PartialEq,
                Deserialize,
                Serialize,
                schemars::JsonSchema,
                settings_value::SettingsValue,
            )]
            #[serde(rename_all = "snake_case")]
            #[schemars(description = $description, rename_all = "snake_case")]
            pub enum $name {
                $($(#[$vmeta])* $variant,)*
            }
        };
    }

    setting_enum!(
        /// How far back each chat's history is fetched (`sync.history`).
        HistoryWindow, "How far back each chat's history is fetched.", {
            /// The newest messages only.
            RecentOnly,
            Month,
            #[default]
            HalfYear,
            Year,
            All,
        }
    );

    setting_enum!(
        /// Whose history is fetched back to the window (`sync.backfill`).
        BackfillChats, "Which chats' history is fetched back to the window.", {
            #[default]
            All,
            /// Favourites, direct and group messages, and the chat on screen.
            FavoritesAndDirect,
        }
    );

    setting_enum!(
        /// What happens to chats I left or lost (`sync.former_chats`).
        FormerChats, "What happens to the messages of chats you left, were removed from or that were archived.", {
            DeleteAtOnce,
            #[default]
            KeepDays,
            KeepForever,
        }
    );

    setting_enum!(
        /// Which attachments download in the background (`sync.auto_download`).
        AutoDownloads, "Which attachments download in the background.", {
            #[default]
            All,
            Images,
            Off,
        }
    );

    setting_enum!(
        /// How fast the background sync asks the server (`sync.request_rate`).
        RequestRate, "How fast the background sync sends requests.", {
            /// 4 a second.
            Gentle,
            /// 8 a second, under the server's default limit.
            #[default]
            Normal,
            /// No limit of its own; the server's limits still apply.
            Fast,
        }
    );

    define_settings_group!(OfflineSettings, settings: [
        history: SyncHistory {
            type: HistoryWindow,
            default: HistoryWindow::HalfYear,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.history",
            description: "How far back each chat's history is fetched in the background, so it can be read and searched offline. Older messages leave this computer, except saved ones and each chat's newest page.",
        },
        backfill: SyncBackfill {
            type: BackfillChats,
            default: BackfillChats::All,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.backfill",
            description: "Whose history is fetched back that far: every chat you're in, or your favourites, direct and group messages and the chat on screen. The newest messages of every chat are fetched either way.",
        },
        former_chats: SyncFormerChats {
            type: FormerChats,
            default: FormerChats::KeepDays,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.former_chats",
            description: "Chats you left, were removed from or that were archived stay readable under Former chats for some days, for good, or not at all.",
        },
        former_chats_days: SyncFormerChatsDays {
            type: usize,
            default: 90,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.former_chats_days",
            description: "How many days a former chat is kept, counted from when you left it.",
        },
        auto_download: SyncAutoDownload {
            type: AutoDownloads,
            default: AutoDownloads::All,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.auto_download",
            description: "Which attachments download in the background, so they open at once and offline. The others download when you open them.",
        },
        download_limit_mb: SyncDownloadLimit {
            type: usize,
            default: 100,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.download_limit_mb",
            description: "Larger attachments (in MB) download only when opened; 0 for no limit.",
        },
        attachment_quota_gb: SyncAttachmentQuota {
            type: usize,
            default: 10,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.attachment_quota_gb",
            description: "Disk space (in GB) for downloaded attachments, per account; over it, the least recently opened lose their bytes but stay searchable. 0 for no limit.",
        },
        extract_text: SyncExtractText {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.extract_text",
            description: "Read the text of downloaded attachments (documents, PDFs, spreadsheets, code) so local search finds what's inside them.",
        },
        request_rate: SyncRequestRate {
            type: RequestRate,
            default: RequestRate::Normal,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "sync.request_rate",
            description: "How fast the background sync sends requests to the server. Fast has no limit of its own; the server's limits still apply.",
        },
        delete_unused_days: StorageDeleteUnused {
            type: usize,
            default: 0,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "storage.delete_unused_days",
            description: "At each start, the local data of accounts you're signed out of and haven't opened for this many days is deleted; 0 never. Signed-in accounts are kept.",
        },
    ]);

    const DAY: u64 = 24 * 60 * 60;
    const MB: u64 = 1 << 20;
    const GB: u64 = 1 << 30;

    /// The engine's history window.
    pub fn engine_history(window: HistoryWindow) -> mm_sync::History {
        use mm_sync::History;
        match window {
            HistoryWindow::RecentOnly => History::Off,
            HistoryWindow::Month => History::Days(30),
            HistoryWindow::HalfYear => History::Days(180),
            HistoryWindow::Year => History::Days(365),
            HistoryWindow::All => History::All,
        }
    }

    /// What the engines run with.
    pub fn sync_settings(settings: &OfflineSettings) -> mm_sync::SyncSettings {
        use mm_sync::{AutoDownload, Backfill, Rate};
        let defaults = mm_sync::SyncSettings::default();
        mm_sync::SyncSettings {
            rate: match settings.request_rate.value() {
                RequestRate::Gentle => Rate::GENTLE,
                RequestRate::Normal => Rate::NORMAL,
                RequestRate::Fast => Rate::FAST,
            },
            history: engine_history(*settings.history.value()),
            backfill: match settings.backfill.value() {
                BackfillChats::All => Backfill::All,
                BackfillChats::FavoritesAndDirect => Backfill::FavoritesAndDirect,
            },
            former_retention: match settings.former_chats.value() {
                FormerChats::DeleteAtOnce => Some(Duration::ZERO),
                FormerChats::KeepDays => Some(Duration::from_secs(
                    (*settings.former_chats_days.value()).max(1) as u64 * DAY,
                )),
                FormerChats::KeepForever => None,
            },
            files: mm_sync::FileSettings {
                auto: match settings.auto_download.value() {
                    AutoDownloads::All => AutoDownload::All,
                    AutoDownloads::Images => AutoDownload::Images,
                    AutoDownloads::Off => AutoDownload::Off,
                },
                size_limit: match *settings.download_limit_mb.value() {
                    0 => None,
                    mb => Some(mb as u64 * MB),
                },
                quota: match *settings.attachment_quota_gb.value() {
                    0 => None,
                    gb => Some(gb as u64 * GB),
                },
            },
            extract_text: *settings.extract_text.value(),
            ..defaults
        }
    }
}

pub use offline::OfflineSettings;
