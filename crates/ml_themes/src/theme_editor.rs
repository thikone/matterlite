// SPDX-License-Identifier: AGPL-3.0-only

//! The theme colour editor (M9 step 6b): a panel in the theme chooser's place that edits a
//! theme's base colours (background, text, accent, details) and its chat palette, with the
//! theme shown on the whole window as it changes.
//!
//! - A row per colour; the selected one is changed with its hex value or the hue,
//!   saturation, lightness and opacity sliders.
//! - A chat colour the theme doesn't set is derived from the base colours ("auto"); changing
//!   it sets it, Reset makes it derived again.
//! - Save writes the theme as YAML: a custom theme in place, any other theme as a new file in
//!   the themes folder (a copy). The theme then becomes the one for the chooser's mode.
//!   Cancel puts the theme back.
//!
//! [`ThemeDraft`] is the edited theme without the view, for tests.

use std::path::PathBuf;

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use pathfinder_color::ColorU;
use ui_components::{Component as _, Options as _, button};
use warp_core::paths::themes_dir;
use warp_core::ui::theme::chat::{MATTERMOST_KEYS, parse_css_color};
use warp_core::ui::theme::{Details, Fill, WarpTheme};
use warp_core::ui::tooltips::{button_tooltip, esc_label, tooltip_button};
use warpui::elements::{
    Align, Border, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CornerRadius, CrossAxisAlignment, Expanded, Flex, Hoverable, MainAxisAlignment,
    MainAxisSize, MouseStateHandle, ParentElement, Radius, Rect, ScrollbarWidth, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{FixedBinding, Keystroke};
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::ui_components::components::{UiComponent, UiComponentStyles};
use warpui::ui_components::slider::SliderStateHandle;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::appearance::{Appearance, AppearanceManager};
use crate::preview::render_preview;
use crate::theme::{ThemeKind, WarpThemeConfig};
use crate::theme_chooser::{ThemeChooserMode, save_theme_choice};
use crate::theme_files;

/// The chat colours' labels, in the editor's order (the keys of [`MATTERMOST_KEYS`]).
pub const CHAT_LABELS: &[(&str, &str)] = &[
    ("sidebar_bg", "Sidebar background"),
    ("sidebar_text", "Sidebar text"),
    ("sidebar_unread_text", "Sidebar unread text"),
    ("sidebar_hover_bg", "Sidebar hover background"),
    ("sidebar_active_border", "Sidebar active border"),
    ("sidebar_active_text", "Sidebar active text"),
    ("sidebar_header_bg", "Sidebar header background"),
    ("sidebar_header_text", "Sidebar header text"),
    ("team_bar_bg", "Team bar background"),
    ("online", "Online indicator"),
    ("away", "Away indicator"),
    ("dnd", "Do not disturb indicator"),
    ("mention_badge_bg", "Mention badge"),
    ("mention_badge_text", "Mention badge text"),
    ("mention_highlight_bg", "Mention highlight background"),
    ("mention_highlight_link", "Mention highlight link"),
    ("new_message_separator", "New messages line"),
    ("link", "Link"),
    ("button_bg", "Button background"),
    ("button_text", "Button text"),
    ("error_text", "Error text"),
];

/// One colour of the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The background, or one end of a gradient background.
    Background(usize),
    Foreground,
    /// The accent, or one end of a gradient accent.
    Accent(usize),
    /// A chat colour, by its place in [`CHAT_LABELS`].
    Chat(usize),
}

/// The theme being edited.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeDraft {
    pub theme: WarpTheme,
}

impl ThemeDraft {
    pub fn new(theme: WarpTheme) -> Self {
        Self { theme }
    }

    /// The base colours' slots: two for a gradient.
    pub fn base_slots(&self) -> Vec<Slot> {
        let mut slots: Vec<Slot> = (0..self.theme.background().stops().len())
            .map(Slot::Background)
            .collect();
        slots.push(Slot::Foreground);
        slots.extend((0..self.theme.accent().stops().len()).map(Slot::Accent));
        slots
    }

    pub fn chat_slots() -> impl Iterator<Item = Slot> {
        (0..CHAT_LABELS.len()).map(Slot::Chat)
    }

    pub fn label(&self, slot: Slot) -> String {
        let end = |fill: Fill, index: usize| match (fill, index) {
            (Fill::VerticalGradient(_), 0) => " (top)",
            (Fill::VerticalGradient(_), _) => " (bottom)",
            (Fill::HorizontalGradient(_), 0) => " (left)",
            (Fill::HorizontalGradient(_), _) => " (right)",
            (Fill::Solid(_), _) => "",
        };
        match slot {
            Slot::Background(index) => format!("Background{}", end(self.theme.background(), index)),
            Slot::Foreground => "Text".to_owned(),
            Slot::Accent(index) => format!("Accent{}", end(self.theme.accent(), index)),
            Slot::Chat(index) => CHAT_LABELS
                .get(index)
                .map(|(_, label)| (*label).to_owned())
                .unwrap_or_default(),
        }
    }

    /// The colour shown for `slot` (a derived chat colour if the theme doesn't set it).
    pub fn color(&self, slot: Slot) -> ColorU {
        match slot {
            Slot::Background(index) => stop(self.theme.background(), index),
            Slot::Foreground => self.theme.foreground().into_solid(),
            Slot::Accent(index) => stop(self.theme.accent(), index),
            Slot::Chat(index) => CHAT_LABELS
                .get(index)
                .and_then(|(field, _)| self.theme.chat().get(field))
                .unwrap_or(ColorU::black()),
        }
    }

    /// Whether the theme sets `slot` itself; a chat colour it doesn't set is derived.
    pub fn is_set(&self, slot: Slot) -> bool {
        match slot {
            Slot::Chat(index) => CHAT_LABELS.get(index).is_some_and(|(field, _)| {
                self.theme
                    .chat_overrides()
                    .is_some_and(|chat| chat.get(field).is_some())
            }),
            _ => true,
        }
    }

    pub fn set_color(&mut self, slot: Slot, color: ColorU) {
        match slot {
            Slot::Background(index) => {
                let fill = self.theme.background().with_stop(index, color);
                self.theme.set_background(fill);
            }
            Slot::Foreground => self.theme.set_foreground(color),
            Slot::Accent(index) => {
                let fill = self.theme.accent().with_stop(index, color);
                self.theme.set_accent(fill);
            }
            Slot::Chat(index) => self.set_chat(index, Some(color)),
        }
    }

    /// Makes a chat colour derived again; the base colours have nothing to reset to.
    pub fn reset(&mut self, slot: Slot) {
        if let Slot::Chat(index) = slot {
            self.set_chat(index, None);
        }
    }

    fn set_chat(&mut self, index: usize, color: Option<ColorU>) {
        let Some((field, _)) = CHAT_LABELS.get(index) else {
            return;
        };
        let mut chat = self.theme.chat_overrides().cloned().unwrap_or_default();
        chat.set(field, color);
        self.theme = self.theme.clone().with_chat(chat);
    }

    /// "Darker" or "Lighter": how the UI's surfaces step away from the background.
    pub fn details_label(&self) -> &'static str {
        match self.theme.details_kind() {
            Details::Darker => "Darker",
            Details::Lighter => "Lighter",
            Details::Custom(_) => "Custom",
        }
    }

    /// Darker → Lighter → Darker (custom details become Darker).
    pub fn toggle_details(&mut self) {
        let next = match self.theme.details_kind() {
            Details::Darker => Details::Lighter,
            _ => Details::Darker,
        };
        self.theme.set_details(next);
    }

    pub fn name(&self) -> String {
        self.theme.name().unwrap_or_default()
    }
}

fn stop(fill: Fill, index: usize) -> ColorU {
    fill.stops()
        .get(index)
        .copied()
        .unwrap_or_else(|| fill.into_solid())
}

/// `#rrggbb`, or `#rrggbbaa` when not opaque.
pub fn hex(color: ColorU) -> String {
    if color.a == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color.r, color.g, color.b, color.a
        )
    }
}

/// A colour typed in: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(…)` or `rgba(…)`; the `#` may be
/// left out.
pub fn parse_color(text: &str) -> Option<ColorU> {
    let text = text.trim();
    let hex_digits = text.strip_prefix('#').unwrap_or(text);
    if hex_digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return match hex_digits.len() {
            8 => u32::from_str_radix(hex_digits, 16)
                .ok()
                .map(ColorU::from_u32),
            3 | 6 => parse_css_color(&format!("#{hex_digits}")),
            _ => None,
        };
    }
    parse_css_color(text)
}

/// Hue (0–360), saturation and lightness (0–1).
pub fn to_hsl(color: ColorU) -> (f32, f32, f32) {
    let (r, g, b) = (
        color.r as f32 / 255.,
        color.g as f32 / 255.,
        color.b as f32 / 255.,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.;
    let delta = max - min;
    if delta < f32::EPSILON {
        return (0., 0., lightness);
    }
    let saturation = delta / (1. - (2. * lightness - 1.).abs());
    let hue = if max == r {
        60. * (((g - b) / delta).rem_euclid(6.))
    } else if max == g {
        60. * ((b - r) / delta + 2.)
    } else {
        60. * ((r - g) / delta + 4.)
    };
    (hue, saturation.clamp(0., 1.), lightness)
}

pub fn from_hsl(hue: f32, saturation: f32, lightness: f32, alpha: u8) -> ColorU {
    let chroma = (1. - (2. * lightness - 1.).abs()) * saturation;
    let h = hue.rem_euclid(360.) / 60.;
    let x = chroma * (1. - (h.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match h as u32 {
        0 => (chroma, x, 0.),
        1 => (x, chroma, 0.),
        2 => (0., chroma, x),
        3 => (0., x, chroma),
        4 => (x, 0., chroma),
        _ => (chroma, 0., x),
    };
    let m = lightness - chroma / 2.;
    let channel = |value: f32| ((value + m).clamp(0., 1.) * 255.).round() as u8;
    ColorU::new(channel(r), channel(g), channel(b), alpha)
}

/// The sliders: hue, saturation, lightness, opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Hue,
    Saturation,
    Lightness,
    Opacity,
}

const CHANNELS: [Channel; 4] = [
    Channel::Hue,
    Channel::Saturation,
    Channel::Lightness,
    Channel::Opacity,
];

impl Channel {
    fn label(self) -> &'static str {
        match self {
            Channel::Hue => "Hue",
            Channel::Saturation => "Saturation",
            Channel::Lightness => "Lightness",
            Channel::Opacity => "Opacity",
        }
    }

    fn max(self) -> f32 {
        match self {
            Channel::Hue => 360.,
            _ => 100.,
        }
    }
}

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    app.register_fixed_bindings([FixedBinding::new(
        "escape",
        ThemeEditorAction::Cancel,
        id!("ThemeEditor"),
    )]);
}

#[derive(Clone, Debug)]
pub enum ThemeEditorAction {
    Select(Slot),
    Channel(Channel, f32),
    Reset,
    ToggleDetails,
    Save,
    Cancel,
}

#[derive(Clone, Debug)]
pub enum ThemeEditorEvent {
    /// Saved or cancelled: the host shows the chooser again.
    Close,
}

#[derive(Default)]
struct Buttons {
    close: MouseStateHandle,
    details: MouseStateHandle,
    reset: MouseStateHandle,
    cancel: button::Button,
    save: button::Button,
}

pub struct ThemeEditor {
    draft: ThemeDraft,
    /// The custom theme's file, written in place; none: Save writes a new file.
    file: Option<PathBuf>,
    /// The custom theme's name before editing (it may keep it).
    original_name: Option<String>,
    mode: ThemeChooserMode,
    selected: Slot,
    /// The selected colour as hue, saturation, lightness and alpha; kept while the sliders
    /// move, so the hue survives a grey.
    hsla: (f32, f32, f32, u8),
    name_editor: ViewHandle<EditorView>,
    hex_editor: ViewHandle<EditorView>,
    rows: Vec<MouseStateHandle>,
    sliders: [SliderStateHandle; 4],
    scroll: ClippedScrollStateHandle,
    buttons: Buttons,
    error: Option<String>,
}

impl ThemeEditor {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let editor = |ctx: &mut ViewContext<Self>| {
            let options = SingleLineEditorOptions {
                text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
                ..Default::default()
            };
            ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx))
        };
        let name_editor = editor(ctx);
        let hex_editor = editor(ctx);
        ctx.subscribe_to_view(&name_editor, |me, _, event, ctx| me.name_event(event, ctx));
        ctx.subscribe_to_view(&hex_editor, |me, _, event, ctx| me.hex_event(event, ctx));
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        let theme = Appearance::as_ref(ctx).theme().clone();
        Self {
            draft: ThemeDraft::new(theme),
            file: None,
            original_name: None,
            mode: ThemeChooserMode::SystemAgnostic,
            selected: Slot::Background(0),
            hsla: (0., 0., 0., 255),
            name_editor,
            hex_editor,
            rows: Vec::new(),
            sliders: Default::default(),
            scroll: Default::default(),
            buttons: Default::default(),
            error: None,
        }
    }

    /// Starts editing `kind`'s theme (`theme`) for `mode`'s setting. A custom theme is saved in
    /// place; any other theme is saved as a copy.
    pub fn open(
        &mut self,
        kind: &ThemeKind,
        mut theme: WarpTheme,
        mode: ThemeChooserMode,
        ctx: &mut ViewContext<Self>,
    ) {
        self.mode = mode;
        self.error = None;
        match kind {
            ThemeKind::Custom(custom) | ThemeKind::CustomBase16(custom) => {
                self.file = Some(custom.path());
                self.original_name = Some(custom.name());
                theme.set_name(custom.name());
            }
            _ => {
                self.file = None;
                self.original_name = None;
                let name = theme_files::base_name(kind, &theme);
                let taken = AppearanceManager::as_ref(ctx).theme_names();
                theme.set_name(theme_files::unique_name(&format!("{name} copy"), &taken));
            }
        }
        self.draft = ThemeDraft::new(theme);
        self.rows = (0..self.draft.base_slots().len() + CHAT_LABELS.len())
            .map(|_| MouseStateHandle::default())
            .collect();
        let name = self.draft.name();
        self.name_editor
            .update(ctx, |editor, ctx| editor.set_buffer_text(&name, ctx));
        self.select(Slot::Background(0), ctx);
        self.preview(ctx);
        ctx.notify();
    }

    pub fn draft(&self) -> &ThemeDraft {
        &self.draft
    }

    pub fn selected(&self) -> Slot {
        self.selected
    }

    /// Where Save writes: the theme's own file, or none for a new one.
    pub fn file(&self) -> Option<&PathBuf> {
        self.file.as_ref()
    }

    fn preview(&self, ctx: &mut ViewContext<Self>) {
        let theme = self.draft.theme.clone();
        AppearanceManager::handle(ctx)
            .update(ctx, |manager, ctx| manager.set_preview_theme(theme, ctx));
    }

    pub fn select(&mut self, slot: Slot, ctx: &mut ViewContext<Self>) {
        self.selected = slot;
        self.sync_from_color(ctx);
        ctx.notify();
    }

    /// The sliders and the hex field follow the selected colour.
    fn sync_from_color(&mut self, ctx: &mut ViewContext<Self>) {
        let color = self.draft.color(self.selected);
        let (h, s, l) = to_hsl(color);
        self.hsla = (h, s, l, color.a);
        for slider in &self.sliders {
            slider.reset_offset();
        }
        let text = hex(color);
        self.hex_editor
            .update(ctx, |editor, ctx| editor.set_buffer_text(&text, ctx));
    }

    /// Sets the selected colour and shows the theme.
    pub fn set_color(&mut self, color: ColorU, ctx: &mut ViewContext<Self>) {
        self.draft.set_color(self.selected, color);
        self.preview(ctx);
        ctx.notify();
    }

    pub fn set_channel(&mut self, channel: Channel, value: f32, ctx: &mut ViewContext<Self>) {
        let (h, s, l, a) = &mut self.hsla;
        match channel {
            Channel::Hue => *h = value.clamp(0., 360.),
            Channel::Saturation => *s = (value / 100.).clamp(0., 1.),
            Channel::Lightness => *l = (value / 100.).clamp(0., 1.),
            Channel::Opacity => *a = (value / 100. * 255.).round().clamp(0., 255.) as u8,
        }
        let color = from_hsl(self.hsla.0, self.hsla.1, self.hsla.2, self.hsla.3);
        self.set_color(color, ctx);
        let text = hex(color);
        self.hex_editor
            .update(ctx, |editor, ctx| editor.set_buffer_text(&text, ctx));
    }

    fn reset_selected(&mut self, ctx: &mut ViewContext<Self>) {
        self.draft.reset(self.selected);
        self.sync_from_color(ctx);
        self.preview(ctx);
        ctx.notify();
    }

    fn toggle_details(&mut self, ctx: &mut ViewContext<Self>) {
        self.draft.toggle_details();
        self.preview(ctx);
        ctx.notify();
    }

    fn name_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Edited(_) => {
                let name = self.name_editor.as_ref(ctx).buffer_text(ctx);
                self.draft.theme.set_name(name);
                self.error = None;
                ctx.notify();
            }
            EditorEvent::Enter => self.save(ctx),
            EditorEvent::Escape => self.cancel(ctx),
            _ => {}
        }
    }

    fn hex_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Edited(_) => {
                let text = self.hex_editor.as_ref(ctx).buffer_text(ctx);
                // The field also shows what the sliders set; only a different colour counts.
                if let Some(color) = parse_color(&text)
                    && color != self.draft.color(self.selected)
                {
                    self.draft.set_color(self.selected, color);
                    let (h, s, l) = to_hsl(color);
                    self.hsla = (h, s, l, color.a);
                    for slider in &self.sliders {
                        slider.reset_offset();
                    }
                    self.preview(ctx);
                    ctx.notify();
                }
            }
            EditorEvent::Escape => self.cancel(ctx),
            _ => {}
        }
    }

    pub fn cancel(&mut self, ctx: &mut ViewContext<Self>) {
        AppearanceManager::handle(ctx).update(ctx, |manager, ctx| manager.clear_preview_theme(ctx));
        ctx.emit(ThemeEditorEvent::Close);
    }

    /// Writes the theme (in place, or as a new file), makes it the theme for the mode, and
    /// closes.
    pub fn save(&mut self, ctx: &mut ViewContext<Self>) {
        let name = self.draft.name().trim().to_owned();
        if name.is_empty() {
            self.error = Some("Give the theme a name.".to_owned());
            ctx.notify();
            return;
        }
        let mut taken = AppearanceManager::as_ref(ctx).theme_names();
        if let Some(original) = &self.original_name {
            taken.retain(|other| other != original);
        }
        if theme_files::unique_name(&name, &taken) != name {
            self.error = Some(format!(
                "A theme called {name} exists already. Choose another name."
            ));
            ctx.notify();
            return;
        }
        let mut theme = self.draft.theme.clone();
        theme.set_name(name.clone());
        let dir = themes_dir();
        let assets = warpui::assets::asset_cache::AssetCache::as_ref(ctx);
        let result = match &self.file {
            Some(path) => theme_files::write_theme(&theme, path, &dir).map(|()| path.clone()),
            None => theme_files::save_new_theme(&theme, &dir, |asset| assets.bundled_bytes(asset)),
        };
        match result {
            Ok(path) => {
                let kind = WarpThemeConfig::file_to_theme(name, path);
                AppearanceManager::handle(ctx).update(ctx, |manager, ctx| {
                    manager.clear_preview_theme(ctx);
                    manager.reload_themes(ctx);
                });
                save_theme_choice(self.mode, &kind, ctx);
                ctx.emit(ThemeEditorEvent::Close);
            }
            Err(error) => {
                log::warn!("Couldn't save the theme: {error:#}");
                self.error = Some(format!("Couldn't save the theme: {error:#}"));
                ctx.notify();
            }
        }
    }

    fn render_row(&self, index: usize, slot: Slot, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.active_ui_text_color().into_solid();
        let hint = theme.hint_text_color(theme.background()).into_solid();
        let color = self.draft.color(slot);
        let set = self.draft.is_set(slot);
        let selected = self.selected == slot;
        let label = self.draft.label(slot);
        let selected_bg = theme.surface_2().into_solid();
        let hover_bg = theme.surface_1().into_solid();
        let outline = theme.outline().into_solid();
        let state = self.rows.get(index).cloned().unwrap_or_default();
        Hoverable::new(state, move |state| {
            let swatch = ConstrainedBox::new(
                Rect::new()
                    .with_background_color(color)
                    .with_border(Border::all(1.).with_border_color(outline))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
                    .finish(),
            )
            .with_width(16.)
            .with_height(16.)
            .finish();
            let value = if set {
                hex(color)
            } else {
                format!("auto {}", hex(color))
            };
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_child(swatch)
                .with_child(
                    Expanded::new(
                        1.,
                        Text::new_inline(label.clone(), font, size)
                            .with_color(text)
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    Text::new_inline(value, font, size - 1.)
                        .with_color(if set { text } else { hint })
                        .finish(),
                )
                .finish();
            let mut container = Container::new(row)
                .with_horizontal_padding(12.)
                .with_vertical_padding(5.);
            if selected {
                container = container.with_background_color(selected_bg);
            } else if state.is_hovered() {
                container = container.with_background_color(hover_bg);
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(ThemeEditorAction::Select(slot)))
        .finish()
    }

    fn render_list(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.active_ui_text_color().into_solid();
        let heading = |title: &'static str| {
            Container::new(
                Text::new_inline(title, font, size)
                    .with_color(text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .with_horizontal_padding(12.)
            .with_padding_top(10.)
            .with_padding_bottom(4.)
            .finish()
        };
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        list.add_child(heading("Base colours"));
        let base = self.draft.base_slots();
        for (index, slot) in base.iter().enumerate() {
            list.add_child(self.render_row(index, *slot, appearance));
        }
        // Details: how surfaces step away from the background.
        let details = self.draft.details_label();
        let surface = theme.surface_2().into_solid();
        list.add_child(
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Expanded::new(
                            1.,
                            Text::new_inline("Surfaces", font, size)
                                .with_color(text)
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(small_button(
                        details,
                        button_tooltip(appearance, "Show more or fewer surface colours", None),
                        &self.buttons.details,
                        font,
                        size - 1.,
                        text,
                        surface,
                        ThemeEditorAction::ToggleDetails,
                    ))
                    .finish(),
            )
            .with_horizontal_padding(12.)
            .with_vertical_padding(4.)
            .finish(),
        );
        list.add_child(heading("Chat colours"));
        for (offset, slot) in ThemeDraft::chat_slots().enumerate() {
            list.add_child(self.render_row(base.len() + offset, slot, appearance));
        }
        let scroll_color = theme.disabled_text_color(theme.background()).into_solid();
        ClippedScrollable::vertical(
            self.scroll.clone(),
            Container::new(list.finish())
                .with_padding_bottom(8.)
                .finish(),
            ScrollbarWidth::Auto,
            scroll_color.into(),
            theme
                .main_text_color(theme.background())
                .into_solid()
                .into(),
            warpui::elements::Fill::None,
        )
        .finish()
    }

    fn render_picker(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.active_ui_text_color().into_solid();
        let hint = theme.hint_text_color(theme.background()).into_solid();
        let surface = theme.surface_2().into_solid();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mut title = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(self.draft.label(self.selected), font, size)
                        .with_color(text)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                )
                .finish(),
            );
        if self.draft.is_set(self.selected) && matches!(self.selected, Slot::Chat(_)) {
            title.add_child(small_button(
                "Reset",
                button_tooltip(appearance, "Give the colour the theme's own again", None),
                &self.buttons.reset,
                font,
                size - 1.,
                text,
                surface,
                ThemeEditorAction::Reset,
            ));
        } else if matches!(self.selected, Slot::Chat(_)) {
            title.add_child(
                Text::new_inline("auto", font, size - 1.)
                    .with_color(hint)
                    .finish(),
            );
        }
        column.add_child(title.finish());
        column.add_child(
            Container::new(
                Container::new(ChildView::new(&self.hex_editor).finish())
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(5.)
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
            )
            .with_margin_top(6.)
            .finish(),
        );
        let (h, s, l, a) = self.hsla;
        let values = [h, s * 100., l * 100., a as f32 / 255. * 100.];
        for (index, channel) in CHANNELS.into_iter().enumerate() {
            let slider = appearance
                .ui_builder()
                .slider(self.sliders[index].clone())
                .with_range(0.0..channel.max())
                .with_default_value(values[index])
                .with_thumb_size(14.)
                // The default white thumb disappears on a light panel.
                .with_thumb_fill(theme.accent().into_solid().into())
                .with_track_fill(theme.outline().into_solid().into())
                .on_drag(move |ctx, _, value| {
                    ctx.dispatch_typed_action(ThemeEditorAction::Channel(channel, value))
                })
                .on_change(move |ctx, _, value| {
                    ctx.dispatch_typed_action(ThemeEditorAction::Channel(channel, value))
                })
                .with_style(UiComponentStyles {
                    width: Some(SLIDER_WIDTH),
                    ..Default::default()
                })
                .build()
                .finish();
            column.add_child(
                Container::new(
                    Flex::row()
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(
                            ConstrainedBox::new(
                                Text::new_inline(channel.label(), font, size - 1.)
                                    .with_color(hint)
                                    .finish(),
                            )
                            .with_width(72.)
                            .finish(),
                        )
                        .with_child(slider)
                        .finish(),
                )
                .with_margin_top(8.)
                .finish(),
            );
        }
        Container::new(column.finish())
            .with_uniform_padding(12.)
            .with_border(Border::top(1.).with_border_fill(theme.outline()))
            .finish()
    }
}

const SLIDER_WIDTH: f32 = 150.;
const HEADER_HEIGHT: f32 = 34.;

/// A small text button (Darker/Lighter, Reset).
/// A small bordered button; `tooltip`: what a click does.
#[allow(clippy::too_many_arguments)]
fn small_button(
    label: &'static str,
    tooltip: Box<dyn Element>,
    state: &MouseStateHandle,
    font: warpui::fonts::FamilyId,
    size: f32,
    text: ColorU,
    surface: ColorU,
    action: ThemeEditorAction,
) -> Box<dyn Element> {
    tooltip_button(
        state.clone(),
        tooltip,
        ButtonTooltipPosition::Above,
        move |over| {
            Container::new(
                Text::new_inline(label, font, size)
                    .with_color(text)
                    .finish(),
            )
            .with_horizontal_padding(8.)
            .with_vertical_padding(3.)
            .with_background_color(if over {
                surface
            } else {
                ColorU::transparent_black()
            })
            .with_border(Border::all(1.).with_border_color(surface))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

impl Entity for ThemeEditor {
    type Event = ThemeEditorEvent;
}

impl View for ThemeEditor {
    fn ui_name() -> &'static str {
        "ThemeEditor"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            ctx.focus(&self.name_editor);
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.active_ui_text_color().into_solid();
        let hint = theme.hint_text_color(theme.background()).into_solid();

        let close = appearance
            .ui_builder()
            .close_button(20., self.buttons.close.clone())
            .with_tooltip({
                // ReportedIssues.md UI-002
                let tooltip = button_tooltip(appearance, "Close without saving", Some(esc_label()));
                move || tooltip
            })
            .build()
            .on_click(|ctx, _, _| ctx.dispatch_typed_action(ThemeEditorAction::Cancel))
            .finish();
        let header = ConstrainedBox::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Container::new(Align::new(close).finish())
                        .with_margin_right(6.)
                        .finish(),
                )
                .finish(),
        )
        .with_height(HEADER_HEIGHT)
        .finish();

        let saves_to = match self.file.as_ref().and_then(|path| path.file_name()) {
            Some(file) => format!(
                "Save writes {} in the themes folder.",
                file.to_string_lossy()
            ),
            None => "Save writes a copy into the themes folder.".to_owned(),
        };
        let mut top = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        top.add_child(
            Text::new_inline("Edit theme", font, 16.)
                .with_color(text)
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
        );
        top.add_child(
            Container::new(
                Text::new(saves_to, font, size - 2.)
                    .with_color(hint)
                    .finish(),
            )
            .with_margin_top(4.)
            .finish(),
        );
        top.add_child(
            Container::new(
                Container::new(ChildView::new(&self.name_editor).finish())
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(5.)
                    .with_border(Border::all(1.).with_border_fill(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
            )
            .with_margin_top(8.)
            .finish(),
        );
        top.add_child(
            Container::new(render_preview(&self.draft.theme, font))
                .with_margin_top(10.)
                .finish(),
        );

        let buttons = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_spacing(8.)
            .with_child(
                self.buttons.cancel.render(
                    appearance,
                    button::Params {
                        content: button::Content::Label("Cancel".into()),
                        theme: &button::themes::Secondary,
                        options: button::Options {
                            on_click: Some(Box::new(|ctx, _, _| {
                                ctx.dispatch_typed_action(ThemeEditorAction::Cancel)
                            })),
                            tooltip: Some(
                                button::Tooltip::plain("Close without saving")
                                    .with_keys(Keystroke::parse("escape").ok()),
                            ),
                            ..button::Options::default(appearance)
                        },
                    },
                ),
            )
            .with_child(self.buttons.save.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Save".into()),
                    theme: &button::themes::Primary,
                    options: button::Options {
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(ThemeEditorAction::Save)
                        })),
                        tooltip: Some(button::Tooltip::plain("Save the theme and use it")),
                        ..button::Options::default(appearance)
                    },
                },
            ))
            .finish();
        let mut footer = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if let Some(error) = &self.error {
            footer.add_child(
                Container::new(
                    Text::new(error.clone(), font, size - 1.)
                        .with_color(theme.chat().error_text)
                        .finish(),
                )
                .with_margin_bottom(8.)
                .finish(),
            );
        }
        footer.add_child(buttons);

        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(
                Container::new(top.finish())
                    .with_horizontal_padding(12.)
                    .with_padding_bottom(6.)
                    .finish(),
            )
            .with_child(Shrinkable::new(1., self.render_list(appearance)).finish())
            .with_child(self.render_picker(appearance))
            .with_child(
                Container::new(footer.finish())
                    .with_horizontal_padding(12.)
                    .with_padding_bottom(12.)
                    .finish(),
            )
            .finish()
    }
}

impl TypedActionView for ThemeEditor {
    type Action = ThemeEditorAction;

    fn handle_action(&mut self, action: &ThemeEditorAction, ctx: &mut ViewContext<Self>) {
        match action {
            ThemeEditorAction::Select(slot) => self.select(*slot, ctx),
            ThemeEditorAction::Channel(channel, value) => self.set_channel(*channel, *value, ctx),
            ThemeEditorAction::Reset => self.reset_selected(ctx),
            ThemeEditorAction::ToggleDetails => self.toggle_details(ctx),
            ThemeEditorAction::Save => self.save(ctx),
            ThemeEditorAction::Cancel => self.cancel(ctx),
        }
    }
}

#[cfg(test)]
#[path = "theme_editor_tests.rs"]
mod tests;

/// Every chat colour has a label.
const _: () = assert!(CHAT_LABELS.len() == MATTERMOST_KEYS.len());
