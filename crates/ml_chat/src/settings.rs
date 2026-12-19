// SPDX-License-Identifier: AGPL-3.0-only

//! Chat settings in `settings.toml` (`[chats]`).

use settings::SupportedPlatforms;
use settings::macros::define_settings_group;

use crate::tabs::DEFAULT_MAX_TABS;

define_settings_group!(ChatSettings, settings: [
    max_open_tabs: MaxOpenTabs {
        type: usize,
        default: DEFAULT_MAX_TABS,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "chats.max_open_tabs",
        description: "How many unpinned chat tabs stay open; opening another closes the least recently used one.",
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
