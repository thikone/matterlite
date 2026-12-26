// SPDX-License-Identifier: AGPL-3.0-only

//! The label set editor (MatterLite-Sense.md §7), shown in the History pane from the Outline's
//! "Labels…": rows of name, description and the catch-all switch (exactly one), moved up and
//! down with their buttons, "Copy from another chat" to start from an existing set. Saving
//! sends the set ([`mm_sync::Command::SenseLabels`] through the pane) and the chat is
//! relabelled; its segments stay. With a language model allowed in the chat, "Suggest
//! labels for Other" asks it for labels for the catch-all's segments; each can be added.

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use mm_model::ChannelId;
use mm_sense::llm::Suggestion;
use mm_sense::{Label, LabelSet};
use ui_components::{Component as _, Options as _, button};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::color::ColorU;
use warpui::elements::{
    Border, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CornerRadius, CrossAxisAlignment, Empty, Expanded, Flex, Hoverable, MainAxisSize,
    MouseStateHandle, ParentElement, Radius, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::chats_view::{fade, icon};
use crate::message::Palette;

/// The hint under the title: what descriptions are for.
pub const HINT: &str = "Every segment of the chat gets one of these labels. Describe each with \
words that appear in these conversations: they are what the labels are matched by. The \
catch-all takes the segments no other label fits.";

#[derive(Clone, Debug, PartialEq)]
pub enum LabelEditorAction {
    Add,
    Remove(usize),
    /// Moves a row up or down by one.
    Move {
        row: usize,
        up: bool,
    },
    CatchAll(usize),
    ToggleCopy,
    /// Replaces the rows with another chat's set (by its position in the list).
    Copy(usize),
    Save,
    Cancel,
    /// Removes the chat's label set: discovered topics again.
    Clear,
    /// Asks the language model for labels for the catch-all's segments.
    Suggest,
    /// Adds a suggested label (by its position in the list).
    TakeSuggestion(usize),
}

/// Where "Suggest labels" stands.
#[derive(Clone, Debug, PartialEq)]
enum Suggesting {
    /// Offered: the model's name.
    Offer(String),
    Asking(String),
    Got(Vec<Suggestion>),
    Failed(String),
}

pub enum LabelEditorEvent {
    /// Closed without saving.
    Cancel,
    /// The set to save (none: removed); the editor is done.
    Save(Option<LabelSet>),
    /// Asks the language model for labels for the catch-all's segments.
    Suggest,
}

struct Row {
    name: ViewHandle<EditorView>,
    description: ViewHandle<EditorView>,
    catch_all: bool,
    /// Up, down, catch-all, remove.
    states: [MouseStateHandle; 4],
}

/// Another chat's label set to copy from: its name and the set.
pub type OtherSet = (String, LabelSet);

pub struct LabelEditor {
    pub channel: ChannelId,
    title: String,
    rows: Vec<Row>,
    /// The chat had a set when the editor opened ("Remove the label set" is offered).
    had_set: bool,
    others: Vec<OtherSet>,
    copy_open: bool,
    problem: Option<String>,
    scroll: ClippedScrollStateHandle,
    /// Add, copy, each other chat in the copy list, and removing the set.
    links: Vec<MouseStateHandle>,
    save: button::Button,
    cancel: button::Button,
    /// Suggestions from the language model; none when it isn't allowed here.
    suggesting: Option<Suggesting>,
    suggest_states: Vec<MouseStateHandle>,
}

impl Entity for LabelEditor {
    type Event = LabelEditorEvent;
}

impl LabelEditor {
    /// The editor of `channel` (named `title`), starting from its `set`; without one, an empty
    /// label and the catch-all "Other".
    /// `model` is the language model's name when it may be asked for suggestions here.
    pub fn new(
        channel: ChannelId,
        title: String,
        set: Option<LabelSet>,
        others: Vec<OtherSet>,
        model: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let had_set = set.is_some();
        let mut editor = LabelEditor {
            suggesting: model.filter(|_| had_set).map(Suggesting::Offer),
            suggest_states: (0..7).map(|_| MouseStateHandle::default()).collect(),
            channel,
            title,
            rows: Vec::new(),
            had_set,
            links: (0..others.len() + 3)
                .map(|_| MouseStateHandle::default())
                .collect(),
            others,
            copy_open: false,
            problem: None,
            scroll: ClippedScrollStateHandle::default(),
            save: button::Button::default(),
            cancel: button::Button::default(),
        };
        let set = set.unwrap_or_else(|| {
            let mut starter = LabelSet::starter();
            starter.labels.insert(0, Label::default());
            starter
        });
        editor.set_rows(&set, ctx);
        if let Some(first) = editor.rows.first() {
            ctx.focus(&first.name);
        }
        editor
    }

    fn set_rows(&mut self, set: &LabelSet, ctx: &mut ViewContext<Self>) {
        self.rows = set
            .labels
            .iter()
            .map(|label| self.make_row(label, ctx))
            .collect();
        ctx.notify();
    }

    fn make_row(&self, label: &Label, ctx: &mut ViewContext<Self>) -> Row {
        let field = |text: &str, placeholder: &str, ctx: &mut ViewContext<Self>| {
            let options = SingleLineEditorOptions {
                text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
                ..Default::default()
            };
            let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
            let (text, placeholder) = (text.to_owned(), placeholder.to_owned());
            editor.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text(&text, ctx);
                editor.set_placeholder_text(placeholder, ctx);
            });
            ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
                EditorEvent::Enter => me.save(ctx),
                EditorEvent::Escape => ctx.emit(LabelEditorEvent::Cancel),
                EditorEvent::Edited(_) if me.problem.is_some() => {
                    me.problem = None;
                    ctx.notify();
                }
                _ => {}
            });
            editor
        };
        let description = if label.catch_all {
            "Optional: the catch-all takes what no other label fits"
        } else {
            "Words that appear in these conversations"
        };
        Row {
            name: field(&label.name, "Label name", ctx),
            description: field(&label.description, description, ctx),
            catch_all: label.catch_all,
            states: Default::default(),
        }
    }

    /// The set as the rows have it, trimmed.
    pub fn set(&self, app: &AppContext) -> LabelSet {
        LabelSet {
            labels: self
                .rows
                .iter()
                .map(|row| Label {
                    name: row.name.as_ref(app).buffer_text(app),
                    description: row.description.as_ref(app).buffer_text(app),
                    catch_all: row.catch_all,
                })
                .collect(),
        }
        .trimmed()
    }

    fn save(&mut self, ctx: &mut ViewContext<Self>) {
        let set = self.set(ctx);
        match set.problem() {
            Some(problem) => {
                self.problem = Some(problem.describe());
                ctx.notify();
            }
            None => ctx.emit(LabelEditorEvent::Save(Some(set))),
        }
    }

    fn render_row(
        &self,
        i: usize,
        row: &Row,
        palette: &Palette,
        accent: ColorU,
    ) -> Box<dyn Element> {
        let border = palette.border;
        let field = |editor: &ViewHandle<EditorView>| {
            Container::new(ChildView::new(editor).finish())
                .with_horizontal_padding(6.)
                .with_vertical_padding(3.)
                .with_border(Border::all(1.).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish()
        };
        let (text, muted) = (palette.text, palette.muted);
        let icon_button =
            |state: &MouseStateHandle, kind: Icon, enabled: bool, tip: LabelEditorAction| {
                let element = Hoverable::new(state.clone(), move |mouse| {
                    let color = match (enabled, mouse.is_hovered()) {
                        (false, _) => fade(muted, 0.35),
                        (true, true) => text,
                        (true, false) => muted,
                    };
                    Container::new(icon(kind, color, 13.))
                        .with_uniform_padding(3.)
                        .finish()
                });
                if enabled {
                    element
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(tip.clone()))
                        .finish()
                } else {
                    element.finish()
                }
            };
        let last = self.rows.len().saturating_sub(1);
        let (font, small) = (palette.font, palette.size - 3.);
        let on = row.catch_all;
        let radio = Hoverable::new(row.states[2].clone(), move |mouse| {
            let mut dot = Container::new(Empty::new().finish())
                .with_border(Border::all(1.).with_border_color(if on { accent } else { muted }))
                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)));
            if on {
                dot = dot.with_background_color(accent);
            }
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(4.)
                .with_child(
                    ConstrainedBox::new(dot.finish())
                        .with_width(10.)
                        .with_height(10.)
                        .finish(),
                )
                .with_child(
                    Text::new_inline("Catch-all", font, small)
                        .with_color(if on || mouse.is_hovered() {
                            text
                        } else {
                            muted
                        })
                        .finish(),
                )
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(LabelEditorAction::CatchAll(i)))
        .finish();
        let top = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.)
            .with_child(icon_button(
                &row.states[0],
                Icon::ExpandUp,
                i > 0,
                LabelEditorAction::Move { row: i, up: true },
            ))
            .with_child(icon_button(
                &row.states[1],
                Icon::ExpandDown,
                i < last,
                LabelEditorAction::Move { row: i, up: false },
            ))
            .with_child(Expanded::new(1., field(&row.name)).finish())
            .with_child(Container::new(radio).with_margin_left(4.).finish())
            .with_child(icon_button(
                &row.states[3],
                Icon::X,
                self.rows.len() > 1,
                LabelEditorAction::Remove(i),
            ))
            .finish();
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(4.)
                .with_child(top)
                .with_child(
                    Container::new(field(&row.description))
                        .with_margin_left(46.)
                        .finish(),
                )
                .finish(),
        )
        .with_vertical_padding(6.)
        .with_border(Border::bottom(1.).with_border_color(fade(border, 0.6)))
        .finish()
    }

    /// "Suggest labels for Other", then what the model proposes, each with "+ Add".
    fn render_suggestions(&self, suggesting: &Suggesting, palette: &Palette) -> Box<dyn Element> {
        let note = |text: String| {
            Container::new(
                Text::new(text, palette.font, palette.size - 3.)
                    .with_color(palette.muted)
                    .finish(),
            )
            .with_vertical_padding(3.)
            .finish()
        };
        match suggesting {
            Suggesting::Offer(model) => self.render_link(
                &self.suggest_states[6],
                format!("Suggest labels for the catch-all ({model})"),
                LabelEditorAction::Suggest,
                palette,
            ),
            Suggesting::Asking(model) => note(format!("Asking {model} for labels…")),
            Suggesting::Failed(error) => note(format!("No suggestions: {error}")),
            Suggesting::Got(list) if list.is_empty() => {
                note("No suggestions: nothing in the catch-all calls for a label.".to_owned())
            }
            Suggesting::Got(list) => {
                let mut column = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(note("Suggested for the catch-all's segments:".to_owned()));
                for (k, s) in list.iter().enumerate().take(6) {
                    let detail = format!(
                        "{} ({} segment{})",
                        s.description,
                        s.segments.len(),
                        if s.segments.len() == 1 { "" } else { "s" }
                    );
                    column.add_child(
                        Flex::row()
                            .with_main_axis_size(MainAxisSize::Max)
                            .with_cross_axis_alignment(CrossAxisAlignment::Start)
                            .with_spacing(6.)
                            .with_child(
                                Expanded::new(
                                    1.,
                                    Flex::column()
                                        .with_child(
                                            Text::new_inline(
                                                s.name.clone(),
                                                palette.font,
                                                palette.size - 2.,
                                            )
                                            .with_color(palette.text)
                                            .with_style(
                                                Properties::default().weight(Weight::Medium),
                                            )
                                            .finish(),
                                        )
                                        .with_child(
                                            Text::new(detail, palette.font, palette.size - 3.)
                                                .with_color(palette.muted)
                                                .finish(),
                                        )
                                        .finish(),
                                )
                                .finish(),
                            )
                            .with_child(self.render_link(
                                &self.suggest_states[k],
                                "+ Add".to_owned(),
                                LabelEditorAction::TakeSuggestion(k),
                                palette,
                            ))
                            .finish(),
                    );
                }
                Container::new(column.finish())
                    .with_vertical_padding(4.)
                    .finish()
            }
        }
    }

    /// What the language model answered to "Suggest labels".
    pub fn set_suggestions(
        &mut self,
        result: Result<Vec<Suggestion>, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.suggesting = Some(match result {
            Ok(list) => Suggesting::Got(list),
            Err(error) => Suggesting::Failed(error),
        });
        ctx.notify();
    }

    fn render_link(
        &self,
        state: &MouseStateHandle,
        label: String,
        action: LabelEditorAction,
        palette: &Palette,
    ) -> Box<dyn Element> {
        let (font, size, link) = (palette.font, palette.size - 2., palette.link);
        Hoverable::new(state.clone(), move |mouse| {
            let mut text = Text::new_inline(label.clone(), font, size).with_color(link);
            if mouse.is_hovered() {
                text = text.with_style(Properties::default().weight(Weight::Medium));
            }
            Container::new(text.finish())
                .with_vertical_padding(3.)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
    }

    fn button(
        &self,
        button: &button::Button,
        label: &str,
        primary: bool,
        action: LabelEditorAction,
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
                content: button::Content::Label(label.to_owned().into()),
                theme,
                options: button::Options {
                    // what a click does and its key (ReportedIssues.md UI-002)
                    tooltip: match action {
                        LabelEditorAction::Cancel => Some(
                            button::Tooltip::plain("Close without saving")
                                .with_keys(warpui::keymap::Keystroke::parse("escape").ok()),
                        ),
                        LabelEditorAction::Save => Some(
                            button::Tooltip::plain("Save the labels")
                                .with_keys(warpui::keymap::Keystroke::parse("enter").ok()),
                        ),
                        _ => None,
                    },
                    on_click: Some(Box::new(move |ctx, _, _| {
                        ctx.dispatch_typed_action(action.clone())
                    })),
                    ..button::Options::default(appearance)
                },
            },
        )
    }
}

impl View for LabelEditor {
    fn ui_name() -> &'static str {
        "LabelEditor"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let accent = appearance.theme().accent().into_solid();
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Text::new_inline(
                    format!("Labels of {}", self.title),
                    palette.font,
                    palette.size,
                )
                .with_color(palette.text)
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
            )
            .with_child(
                Container::new(
                    Text::new(HINT, palette.font, palette.size - 3.)
                        .with_color(palette.muted)
                        .finish(),
                )
                .with_margin_top(4.)
                .with_margin_bottom(6.)
                .finish(),
            );
        for (i, row) in self.rows.iter().enumerate() {
            body.add_child(self.render_row(i, row, &palette, accent));
        }
        let mut links = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(16.)
            .with_child(self.render_link(
                &self.links[0],
                "+ Add label".to_owned(),
                LabelEditorAction::Add,
                &palette,
            ));
        if !self.others.is_empty() {
            links.add_child(self.render_link(
                &self.links[1],
                "Copy from another chat…".to_owned(),
                LabelEditorAction::ToggleCopy,
                &palette,
            ));
        }
        body.add_child(Container::new(links.finish()).with_margin_top(6.).finish());
        if let Some(suggesting) = &self.suggesting {
            body.add_child(self.render_suggestions(suggesting, &palette));
        }
        if self.had_set {
            let k = self.links.len() - 1;
            body.add_child(self.render_link(
                &self.links[k],
                "Remove the label set (discovered topics again)".to_owned(),
                LabelEditorAction::Clear,
                &palette,
            ));
        }
        if self.copy_open {
            let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Start);
            for (k, (name, set)) in self.others.iter().enumerate() {
                list.add_child(self.render_link(
                    &self.links[k + 2],
                    format!("{name} ({} labels)", set.len()),
                    LabelEditorAction::Copy(k),
                    &palette,
                ));
            }
            body.add_child(Container::new(list.finish()).with_margin_left(12.).finish());
        }
        let text = palette.text;
        let scroll = ClippedScrollable::vertical(
            self.scroll.clone(),
            Container::new(body.finish())
                .with_uniform_padding(12.)
                .finish(),
            warpui::elements::ScrollbarWidth::Auto,
            fade(text, 0.25).into(),
            fade(text, 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish();
        let mut buttons = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.);
        let note = self.problem.clone().unwrap_or_default();
        buttons.add_child(
            Expanded::new(
                1.,
                Text::new(note, palette.font, palette.size - 3.)
                    .with_color(palette.mention_text)
                    .finish(),
            )
            .finish(),
        );
        buttons.add_child(self.button(
            &self.cancel,
            "Cancel",
            false,
            LabelEditorAction::Cancel,
            appearance,
        ));
        buttons.add_child(self.button(
            &self.save,
            "Save",
            true,
            LabelEditorAction::Save,
            appearance,
        ));
        Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Shrinkable::new(1., scroll).finish())
            .with_child(
                Container::new(buttons.finish())
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(8.)
                    .with_border(Border::top(1.).with_border_color(palette.border))
                    .finish(),
            )
            .finish()
    }
}

impl TypedActionView for LabelEditor {
    type Action = LabelEditorAction;

    fn handle_action(&mut self, action: &LabelEditorAction, ctx: &mut ViewContext<Self>) {
        self.problem = None;
        match action {
            LabelEditorAction::Add => {
                let row = self.make_row(&Label::default(), ctx);
                let name = row.name.clone();
                // Before the catch-all.
                let at = self
                    .rows
                    .iter()
                    .position(|r| r.catch_all)
                    .unwrap_or(self.rows.len());
                self.rows.insert(at, row);
                ctx.focus(&name);
            }
            LabelEditorAction::Remove(i) => {
                if self.rows.len() > 1 && *i < self.rows.len() {
                    self.rows.remove(*i);
                }
            }
            LabelEditorAction::Move { row, up } => {
                let other = if *up {
                    row.checked_sub(1)
                } else {
                    Some(row + 1)
                };
                if let Some(other) = other.filter(|&o| o < self.rows.len()) {
                    self.rows.swap(*row, other);
                }
            }
            LabelEditorAction::CatchAll(i) => {
                for (k, row) in self.rows.iter_mut().enumerate() {
                    row.catch_all = k == *i;
                }
            }
            LabelEditorAction::ToggleCopy => self.copy_open = !self.copy_open,
            LabelEditorAction::Copy(k) => {
                if let Some((_, set)) = self.others.get(*k).cloned() {
                    self.set_rows(&set, ctx);
                }
                self.copy_open = false;
            }
            LabelEditorAction::Save => self.save(ctx),
            LabelEditorAction::Cancel => ctx.emit(LabelEditorEvent::Cancel),
            LabelEditorAction::Clear => ctx.emit(LabelEditorEvent::Save(None)),
            LabelEditorAction::Suggest => {
                if let Some(Suggesting::Offer(model)) = self.suggesting.take() {
                    self.suggesting = Some(Suggesting::Asking(model));
                    ctx.emit(LabelEditorEvent::Suggest);
                }
            }
            LabelEditorAction::TakeSuggestion(k) => {
                if let Some(Suggesting::Got(list)) = &mut self.suggesting
                    && *k < list.len()
                {
                    let s = list.remove(*k);
                    let row = self.make_row(
                        &Label {
                            name: s.name,
                            description: s.description,
                            catch_all: false,
                        },
                        ctx,
                    );
                    let at = self
                        .rows
                        .iter()
                        .position(|r| r.catch_all)
                        .unwrap_or(self.rows.len());
                    self.rows.insert(at, row);
                }
                // All taken: nothing more to show.
                if matches!(&self.suggesting, Some(Suggesting::Got(list)) if list.is_empty()) {
                    self.suggesting = None;
                }
            }
        }
        ctx.notify();
    }
}
