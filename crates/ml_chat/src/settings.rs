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
]);

/// Sense settings (`[sense]`, MatterLite-Sense.md §14).
pub mod sense {
    use settings::SupportedPlatforms;
    use settings::macros::define_settings_group;

    define_settings_group!(SenseSettings, settings: [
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

pub use sense::SenseSettings;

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
