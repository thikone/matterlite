// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/window_settings.rs` (`zoom_level`, its steps) and
// `app/src/settings/font.rs` (`font_name`, `font_size`) @ 5bb7bcc6a; the code is new.

//! The window's zoom, the monospace font (M9 step 1b) and the buttons' tooltip delay
//! (ReportedIssues.md UI-002): settings, and the model that applies them to the app's zoom
//! factor, to [`Appearance`] and to WarpUI's buttons.

use settings::Setting as _;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

use crate::Appearance;

/// The zoom levels Ctrl+Wheel and Ctrl+=/- step through, in percent (Warp's
/// `ZoomLevel::VALUES`).
pub const ZOOM_LEVELS: [u16; 15] = [
    50, 60, 70, 80, 90, 100, 110, 125, 150, 175, 200, 225, 250, 300, 350,
];
pub const DEFAULT_ZOOM: u16 = 100;
/// The bundled monospace font, the default.
pub const BUNDLED_MONOSPACE: &str = "Hack";
pub const MONOSPACE_SIZES: (u16, u16) = (8, 32);
/// The buttons' tooltip delay, in milliseconds: its range and step; 0 turns the tooltips off.
pub const BUTTON_TOOLTIP_DELAYS: (u16, u16) = (0, 5000);
pub const BUTTON_TOOLTIP_STEP: u16 = 100;
pub const DEFAULT_BUTTON_TOOLTIP_DELAY: u16 = 2000;

mod display_settings {
    use settings::SupportedPlatforms;
    use settings::macros::define_settings_group;

    define_settings_group!(DisplaySettings, settings: [
        zoom_level: ZoomLevel {
            type: u16,
            default: super::DEFAULT_ZOOM,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "appearance.window.zoom_level",
            description: "The size of everything in the window, in percent (50 to 350). Ctrl+Wheel, Ctrl+= and Ctrl+- change it, Ctrl+0 resets it.",
        },
        monospace_font_name: MonospaceFontName {
            type: String,
            default: String::from(super::BUNDLED_MONOSPACE),
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "appearance.text.font_name",
            description: "The font of code blocks, the composer and the file viewers: Hack (bundled) or an installed monospace font.",
        },
        monospace_font_size: MonospaceFontSize {
            type: u16,
            default: 13,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "appearance.text.font_size",
            description: "The size of the monospace font, in points (8 to 32).",
        },
        button_tooltip_delay: ButtonTooltipDelay {
            type: u16,
            default: super::DEFAULT_BUTTON_TOOLTIP_DELAY,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "appearance.tooltips.button_delay_ms",
            description: "How long the pointer rests on a button before its tooltip shows what it does and its shortcut, in milliseconds (0 to 5000); 0 turns these tooltips off.",
        },
    ]);
}

pub use display_settings::{DisplaySettings, DisplaySettingsChangedEvent};

/// The saved zoom level, within the levels' range.
pub fn zoom_level(app: &AppContext) -> u16 {
    clamp_zoom(*DisplaySettings::as_ref(app).zoom_level.value())
}

fn clamp_zoom(level: u16) -> u16 {
    level.clamp(ZOOM_LEVELS[0], ZOOM_LEVELS[ZOOM_LEVELS.len() - 1])
}

/// The next level up or down from `level`, which needn't be one of [`ZOOM_LEVELS`] (an edited
/// `settings.toml`); `None` at the end.
pub fn next_zoom(level: u16, up: bool) -> Option<u16> {
    if up {
        ZOOM_LEVELS.iter().copied().find(|step| *step > level)
    } else {
        ZOOM_LEVELS.iter().rev().copied().find(|step| *step < level)
    }
}

/// The buttons' tooltip delay as WarpUI's buttons take it: `None` for 0 (off).
pub fn button_tooltip_delay(app: &AppContext) -> Option<std::time::Duration> {
    tooltip_delay_of(*DisplaySettings::as_ref(app).button_tooltip_delay.value())
}

fn tooltip_delay_of(ms: u16) -> Option<std::time::Duration> {
    let ms = ms.clamp(BUTTON_TOOLTIP_DELAYS.0, BUTTON_TOOLTIP_DELAYS.1);
    (ms > 0).then(|| std::time::Duration::from_millis(u64::from(ms)))
}

/// Zooms in or out one level, saving it.
pub fn step_zoom(app: &mut AppContext, up: bool) {
    if let Some(level) = next_zoom(zoom_level(app), up) {
        set_zoom(app, level);
    }
}

pub fn reset_zoom(app: &mut AppContext) {
    set_zoom(app, DEFAULT_ZOOM);
}

pub fn set_zoom(app: &mut AppContext, level: u16) {
    let level = clamp_zoom(level);
    DisplaySettings::handle(app).update(app, |settings, ctx| {
        if *settings.zoom_level.value() != level
            && let Err(err) = settings.zoom_level.set_value(level, ctx)
        {
            log::error!("Couldn't save the zoom level: {err:#}");
        }
    });
}

/// Applies [`DisplaySettings`] at start and whenever they change.
pub struct Display;

impl Entity for Display {
    type Event = ();
}

impl SingletonEntity for Display {}

impl Display {
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        ctx.subscribe_to_model(
            &DisplaySettings::handle(ctx),
            |_, _, event, ctx| match event {
                DisplaySettingsChangedEvent::ZoomLevel { .. } => apply_zoom(ctx),
                DisplaySettingsChangedEvent::MonospaceFontName { .. }
                | DisplaySettingsChangedEvent::MonospaceFontSize { .. } => apply_font(ctx),
                DisplaySettingsChangedEvent::ButtonTooltipDelay { .. } => apply_tooltip_delay(ctx),
            },
        );
        apply_zoom(ctx);
        apply_font(ctx);
        apply_tooltip_delay(ctx);
        Self
    }
}

fn apply_zoom(app: &mut AppContext) {
    let factor = f32::from(zoom_level(app)) / 100.;
    app.set_zoom_factor(factor);
}

fn apply_tooltip_delay(app: &mut AppContext) {
    warpui::ui_components::button::set_tooltip_delay(button_tooltip_delay(app));
}

fn apply_font(app: &mut AppContext) {
    let settings = DisplaySettings::as_ref(app);
    let name = settings.monospace_font_name.value().clone();
    let size = (*settings.monospace_font_size.value()).clamp(MONOSPACE_SIZES.0, MONOSPACE_SIZES.1);
    // The bundled font is loaded under its name; another is loaded from the system the first
    // time. One that can't be found keeps the current font.
    let family = warpui::fonts::Cache::handle(app)
        .update(app, |cache, _| cache.get_or_load_system_font(&name));
    Appearance::handle(app).update(app, |appearance, ctx| {
        match family {
            Ok(family) if family != appearance.monospace_font_family() => {
                appearance.set_monospace_font_family(family, ctx)
            }
            Ok(_) => {}
            Err(err) => log::warn!("The monospace font {name:?} isn't available: {err:#}"),
        }
        if (appearance.monospace_font_size() - f32::from(size)).abs() > f32::EPSILON {
            appearance.set_monospace_font_size(f32::from(size), ctx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_from_any_level_and_stops_at_the_ends() {
        assert_eq!(next_zoom(100, true), Some(110));
        assert_eq!(next_zoom(100, false), Some(90));
        // A level from an edited settings.toml goes to the nearest step.
        assert_eq!(next_zoom(115, true), Some(125));
        assert_eq!(next_zoom(115, false), Some(110));
        assert_eq!(next_zoom(350, true), None);
        assert_eq!(next_zoom(50, false), None);
        assert_eq!(clamp_zoom(20), 50);
        assert_eq!(clamp_zoom(900), 350);
    }

    #[test]
    fn a_tooltip_delay_of_0_turns_button_tooltips_off() {
        // ReportedIssues.md UI-002
        use std::time::Duration;
        assert_eq!(tooltip_delay_of(0), None);
        assert_eq!(tooltip_delay_of(2000), Some(Duration::from_millis(2000)));
        assert_eq!(tooltip_delay_of(9000), Some(Duration::from_millis(5000)));
    }
}
