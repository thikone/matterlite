// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code, after the Mattermost webapp's formatting bar
// (`webapp/channels/src/components/advanced_text_editor/formatting_bar/`, its hooks' widths).

//! The message editors' formatting bar (ReportedIssues.md COMP-003): the formatting buttons,
//! the ones that don't fit in a ⋯ menu, and the "Aa" button that shows or hides them. Whether
//! the bar shows is the webapp's preference (`advanced_text_editor`: `post` for a channel's
//! composer and an edit there, `comment` for a thread's composer, `edit` for an edit in a
//! thread), so both apps share it. The host does what the buttons ask
//! ([`FormattingAction`]).
//!
//! The bar also places the editor's text and buttons ([`FormattingBar::render_field`]), as
//! the webapp does: with the bar, its row under the text; with formatting hidden, the buttons
//! on the text's line while the text is short ([`TextWithTools`]).

use ml_editor::EditorView;
use ml_editor::markdown_format::MarkdownMode;
use ml_workspace::tooltips::{button_tooltip, tooltip_button};
use mm_model::Preference;
use mm_sync::Command;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::menu::{MenuItem, menu_states, render_menu};
use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss,
    Empty, Expanded, Flex, MainAxisSize, MouseStateHandle, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Radius, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::{Action, AppContext, Element, SingletonEntity as _, ViewHandle, WindowId};

use crate::chats_view::{fade, icon};
use crate::composer_view::FORMATTING;
use crate::session::Session;
use crate::text_with_tools::TextWithTools;

/// The webapp's preference category for the bar.
const CATEGORY: &str = "advanced_text_editor";
/// The shortcut of the "Aa" button, the webapp's Ctrl/Cmd+Alt+T.
pub const TOGGLE_BAR: &str = "formatting:toggle_bar";
const MENU_WIDTH: f32 = 220.;
/// The space between the buttons of an editor's row.
const TOOL_SPACING: f32 = 8.;
/// The text's one-line width is measured no further than this (wider than any editor).
const TEXT_WIDTH_LIMIT: f32 = 8192.;

/// Which editor the bar is in, for its preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A channel's composer, or an edit in the channel (`post`).
    Channel,
    /// A thread's composer (`comment`).
    ThreadComposer,
    /// An edit in a thread (`edit`).
    ThreadEdit,
}

impl Place {
    fn preference(self) -> &'static str {
        match self {
            Place::Channel => "post",
            Place::ThreadComposer => "comment",
            Place::ThreadEdit => "edit",
        }
    }

    fn in_thread(self) -> bool {
        self != Place::Channel
    }
}

/// What drawing the bar needs from the app ([`FormattingBar::info`]).
#[derive(Clone, Debug, Default)]
pub struct BarInfo {
    /// The bar shows (the preference).
    pub shown: bool,
    /// How many buttons fit; the rest are in the ⋯ menu.
    pub fitting: usize,
    /// The buttons' keys as shown.
    keys: [Option<String>; 9],
    toggle_keys: Option<String>,
    /// The editor is in a thread: with formatting hidden its buttons stay under the text.
    in_thread: bool,
}

/// What the bar's buttons ask the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormattingAction {
    Format(MarkdownMode),
    /// The "Aa" button or Ctrl/Cmd+Alt+T.
    ToggleBar,
    OpenMore,
    CloseMore,
}

/// The bar's state: its buttons' mouse states, the ⋯ menu's, whether that is open, and where
/// the editor's box is saved (its width decides how many buttons fit).
#[derive(Clone)]
pub struct FormattingBar {
    buttons: [MouseStateHandle; 9],
    more: MouseStateHandle,
    toggle: MouseStateHandle,
    menu: Vec<MouseStateHandle>,
    pub menu_open: bool,
    /// The saved position of the editor's box, and its window.
    pub position_id: String,
    window: WindowId,
}

impl FormattingBar {
    pub fn new(position_id: String, window: WindowId) -> Self {
        Self {
            buttons: Default::default(),
            more: MouseStateHandle::default(),
            toggle: MouseStateHandle::default(),
            menu: menu_states(MarkdownMode::ALL.len()),
            menu_open: false,
            position_id,
            window,
        }
    }

    /// Whether the bar shows in `place` (shown unless the preference hides it, as the webapp).
    pub fn shown(place: Place, app: &AppContext) -> bool {
        let hidden = Session::as_ref(app)
            .store()
            .and_then(|store| {
                store.read().ok().and_then(|store| {
                    store
                        .preference(CATEGORY, place.preference())
                        .map(str::to_owned)
                })
            })
            .is_some_and(|value| value == "true");
        !hidden
    }

    /// Shows or hides the bar in `place`, saved to the server.
    pub fn toggle(place: Place, app: &AppContext) {
        let hidden = Self::shown(place, app);
        Session::as_ref(app).send(Command::SavePreferences(vec![Preference {
            user_id: Default::default(),
            category: CATEGORY.to_owned(),
            name: place.preference().to_owned(),
            value: hidden.to_string(),
        }]));
    }

    /// What drawing the bar needs from the app, read when the host renders (an edit's row is
    /// drawn without the app).
    /// The formatting buttons that fit are counted for the editor's width in the last frame,
    /// as the webapp counts them (`useResponsiveFormattingBar`).
    pub fn info(&self, place: Place, app: &AppContext) -> BarInfo {
        let width = app
            .element_position_by_id_at_last_frame(self.window, &self.position_id)
            .map(|rect| rect.width());
        BarInfo {
            shown: Self::shown(place, app),
            fitting: fitting(width, place.in_thread()),
            keys: FORMATTING.map(|(_, name, _, _)| ml_workspace::keybindings::label(app, name)),
            toggle_keys: ml_workspace::keybindings::label(app, TOGGLE_BAR),
            in_thread: place.in_thread(),
        }
    }

    /// The editor's text and buttons, placed as the webapp's composer places them
    /// (ReportedIssues.md COMP-003).
    /// With the bar: the text, and under it a row with the formatting buttons at the left and
    /// the "Aa" button and `tools` at the right.
    /// With formatting hidden: "Aa" and `tools` on the text's line while the text is short, and
    /// under the text when it reaches them or in a thread ([`TextWithTools`]).
    /// `editor`: the text, at most `max_height` high; `tools`: the host's buttons after "Aa", in
    /// the row's order.
    pub fn render_field<A: Action + Clone>(
        &self,
        info: &BarInfo,
        editor: &ViewHandle<EditorView>,
        max_height: f32,
        tools: Vec<Box<dyn Element>>,
        wrap: fn(FormattingAction) -> A,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let text = ConstrainedBox::new(ChildView::new(editor).finish())
            .with_max_height(max_height)
            .finish();
        let mut right = Flex::row()
            .with_spacing(TOOL_SPACING)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.render_toggle(info, wrap, appearance));
        right.extend(tools);
        if !info.shown {
            let editor = editor.clone();
            let text_width =
                move |app: &AppContext| editor.as_ref(app).one_line_width(TEXT_WIDTH_LIMIT, app);
            return TextWithTools::new(text, right.finish(), text_width)
                .always_under(info.in_thread)
                .finish();
        }
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(TOOL_SPACING)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.render_buttons(info, wrap, appearance))
            .with_child(Expanded::new(1., Empty::new().finish()).finish())
            .with_child(right.finish())
            .finish();
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.)
            .with_child(text)
            .with_child(row)
            .finish()
    }

    /// The buttons that fit and the ⋯ button with its menu, when the bar shows.
    fn render_buttons<A: Action + Clone>(
        &self,
        info: &BarInfo,
        wrap: fn(FormattingAction) -> A,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let fitting = info.fitting;
        let mut row = Flex::row()
            .with_spacing(2.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        let button = |state: &MouseStateHandle, glyph: Icon, tooltip: Box<dyn Element>| {
            tooltip_button(
                state.clone(),
                tooltip,
                ButtonTooltipPosition::Above,
                move |over| {
                    let mut container =
                        Container::new(icon(glyph, if over { text } else { muted }, 16.))
                            .with_uniform_padding(4.)
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                    if over {
                        container = container.with_background_color(fade(text, 0.08));
                    }
                    container.finish()
                },
            )
            .with_cursor(Cursor::PointingHand)
        };
        for (index, (mode, _, label, _)) in FORMATTING.iter().enumerate().take(fitting) {
            let mode = *mode;
            let tip = button_tooltip(appearance, label, info.keys[index].clone());
            row.add_child(
                button(&self.buttons[index], icon_of(mode), tip)
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(wrap(FormattingAction::Format(mode)))
                    })
                    .finish(),
            );
        }
        if fitting < FORMATTING.len() {
            let tip = button_tooltip(appearance, "More formatting", None);
            let more = button(&self.more, Icon::DotsHorizontal, tip)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(wrap(FormattingAction::OpenMore))
                })
                .finish();
            let more = if self.menu_open {
                let items = FORMATTING
                    .iter()
                    .zip(&info.keys)
                    .skip(fitting)
                    .map(|((mode, _, label, _), keys)| {
                        MenuItem::new(*label, wrap(FormattingAction::Format(*mode)))
                            .with_leading(Some(icon(icon_of(*mode), text, 14.)))
                            .with_shortcut(keys.clone())
                            .into()
                    })
                    .collect();
                let menu = render_menu(vec![items], &self.menu, MENU_WIDTH, appearance);
                let menu = Dismiss::new(menu)
                    .on_dismiss(move |ctx, _| {
                        ctx.dispatch_typed_action(wrap(FormattingAction::CloseMore))
                    })
                    .with_anchor(self.more.clone())
                    .finish();
                Stack::new()
                    .with_child(more)
                    .with_positioned_overlay_child(
                        menu,
                        OffsetPositioning::offset_from_parent(
                            vec2f(0., -4.),
                            ParentOffsetBounds::WindowByPosition,
                            ParentAnchor::TopLeft,
                            ChildAnchor::BottomLeft,
                        ),
                    )
                    .finish()
            } else {
                more
            };
            row.add_child(more);
        }
        row.finish()
    }

    /// The "Aa" button: shows or hides the bar, marked while it shows.
    fn render_toggle<A: Action + Clone>(
        &self,
        info: &BarInfo,
        wrap: fn(FormattingAction) -> A,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let shown = info.shown;
        let label = if shown {
            "Hide formatting"
        } else {
            "Show formatting"
        };
        let tip = button_tooltip(appearance, label, info.toggle_keys.clone());
        tooltip_button(
            self.toggle.clone(),
            tip,
            ButtonTooltipPosition::AboveRight,
            move |over| {
                let color = if shown || over { text } else { muted };
                let mut container = Container::new(icon(Icon::FormatLetterCase, color, 18.))
                    .with_uniform_padding(3.)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                if shown {
                    container = container.with_background_color(fade(text, 0.1));
                } else if over {
                    container = container.with_background_color(fade(text, 0.06));
                }
                container.finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(wrap(FormattingAction::ToggleBar)))
        .finish()
    }
}

/// How many formatting buttons fit an editor `width` wide (`None`: not known yet, all of them),
/// in a thread or not (the webapp's `THRESHOLDS_RHS` and `THRESHOLDS_CENTER`): all nine wide,
/// then five, two and one; the rest are in the ⋯ menu.
pub fn fitting(width: Option<f32>, in_thread: bool) -> usize {
    let Some(width) = width else {
        return MarkdownMode::ALL.len();
    };
    let thresholds = if in_thread {
        [(620., 9), (460., 5), (340., 2)]
    } else {
        [(641., 9), (424., 5), (310., 2)]
    };
    thresholds
        .into_iter()
        .find(|(min, _)| width >= *min)
        .map_or(1, |(_, count)| count)
}

/// The button's icon of a formatting.
fn icon_of(mode: MarkdownMode) -> Icon {
    match mode {
        MarkdownMode::Bold => Icon::FormatBold,
        MarkdownMode::Italic => Icon::FormatItalic,
        MarkdownMode::Strike => Icon::FormatStrikethrough,
        MarkdownMode::Heading => Icon::FormatHeading,
        MarkdownMode::Link => Icon::FormatLink,
        MarkdownMode::Code => Icon::FormatCode,
        MarkdownMode::Quote => Icon::FormatQuote,
        MarkdownMode::Bulleted => Icon::FormatBulletedList,
        MarkdownMode::Numbered => Icon::FormatNumberedList,
    }
}

#[cfg(test)]
#[path = "formatting_bar_tests.rs"]
mod tests;
