// SPDX-License-Identifier: AGPL-3.0-only

//! Setting up the language model for Sense (MatterLite-Sense.md §10, §14), shown in the
//! History pane from its footer: the protocol, the endpoint's URL, the model, the API key
//! (kept in the system's secure storage, never shown again) and the tasks. Saving sets it up
//! through [`crate::session::Session::configure_llm`]; no chat text goes anywhere until the
//! user allows it in the footer.

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use mm_sense::llm::{ANTHROPIC_MODEL, ANTHROPIC_URL, Endpoint, Protocol};
use mm_sync::LlmTasks;
use ui_components::{Component as _, Options as _, button};
use warp_core::ui::appearance::Appearance;
use warpui::color::ColorU;
use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Empty,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::chats_view::fade;
use crate::message::Palette;

/// What the editor says about privacy (MatterLite-Sense.md §8).
const PRIVACY: &str = "Chat text goes to this endpoint only after you allow it, and never for \
chats you keep from it. A server on your network still receives the text. Answers are kept in \
the cache, so nothing is asked twice.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LlmEditorAction {
    /// None, OpenAI-compatible, Anthropic.
    Protocol(Option<Protocol>),
    ToggleTitles,
    ToggleLabels,
    ToggleSegments,
    Save,
    Cancel,
}

pub enum LlmEditorEvent {
    Cancel,
    /// The endpoint (none: off), the tasks and the key (none: unchanged, empty: removed).
    Save {
        endpoint: Option<Endpoint>,
        tasks: LlmTasks,
        key: Option<String>,
    },
}

pub struct LlmEditor {
    protocol: Option<Protocol>,
    url: ViewHandle<EditorView>,
    model: ViewHandle<EditorView>,
    key: ViewHandle<EditorView>,
    /// A key is stored: an empty field keeps it.
    has_key: bool,
    tasks: LlmTasks,
    /// None, OpenAI, Anthropic, titles, labels, segments.
    states: [MouseStateHandle; 6],
    save: button::Button,
    cancel: button::Button,
}

impl Entity for LlmEditor {
    type Event = LlmEditorEvent;
}

impl LlmEditor {
    /// The editor starting from `setup` (none: nothing set up yet).
    pub fn new(setup: Option<&mm_sync::LlmSetup>, ctx: &mut ViewContext<Self>) -> Self {
        let field = |text: &str, password: bool, ctx: &mut ViewContext<Self>| {
            let options = SingleLineEditorOptions {
                text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
                is_password: password,
                ..Default::default()
            };
            let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
            let text = text.to_owned();
            editor.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text(&text, ctx)
            });
            ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
                EditorEvent::Enter => me.save(ctx),
                EditorEvent::Escape => ctx.emit(LlmEditorEvent::Cancel),
                _ => {}
            });
            editor
        };
        let endpoint = setup.map(|s| &s.endpoint);
        let mut editor = LlmEditor {
            protocol: endpoint.map(|e| e.protocol),
            url: field(endpoint.map_or("", |e| e.url.as_str()), false, ctx),
            model: field(endpoint.map_or("", |e| e.model.as_str()), false, ctx),
            key: field("", true, ctx),
            has_key: endpoint.is_some_and(|e| e.api_key.is_some()),
            tasks: setup.map_or(
                LlmTasks {
                    titles: true,
                    ..LlmTasks::default()
                },
                |s| s.tasks,
            ),
            states: Default::default(),
            save: button::Button::default(),
            cancel: button::Button::default(),
        };
        editor.placeholders(ctx);
        editor
    }

    /// Placeholders for the protocol: a local server's address and a model, or Anthropic's.
    fn placeholders(&mut self, ctx: &mut ViewContext<Self>) {
        let (url, model) = match self.protocol {
            Some(Protocol::Anthropic) => (ANTHROPIC_URL, ANTHROPIC_MODEL),
            _ => ("http://localhost:1234/v1", "The model's name at the server"),
        };
        let key = if self.has_key {
            "Stored (leave empty to keep it)"
        } else {
            "API key (if the endpoint needs one)"
        };
        for (editor, text) in [(&self.url, url), (&self.model, model), (&self.key, key)] {
            let text = text.to_owned();
            editor.update(ctx, |editor, ctx| editor.set_placeholder_text(text, ctx));
        }
    }

    fn save(&mut self, ctx: &mut ViewContext<Self>) {
        let text =
            |editor: &ViewHandle<EditorView>| editor.as_ref(ctx).buffer_text(ctx).trim().to_owned();
        let key = text(&self.key);
        let endpoint = self.protocol.map(|protocol| Endpoint {
            protocol,
            url: text(&self.url),
            model: text(&self.model),
            api_key: None,
        });
        ctx.emit(LlmEditorEvent::Save {
            // Turning the model off forgets the key too.
            key: match (&endpoint, key.is_empty()) {
                (None, _) => Some(String::new()),
                (Some(_), true) => None,
                (Some(_), false) => Some(key),
            },
            endpoint,
            tasks: self.tasks,
        });
    }

    fn button(
        &self,
        button: &button::Button,
        label: &str,
        primary: bool,
        action: LlmEditorAction,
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
                        LlmEditorAction::Cancel => Some(
                            button::Tooltip::plain("Close without saving")
                                .with_keys(warpui::keymap::Keystroke::parse("escape").ok()),
                        ),
                        LlmEditorAction::Save => Some(
                            button::Tooltip::plain("Save the language model's setup")
                                .with_keys(warpui::keymap::Keystroke::parse("enter").ok()),
                        ),
                        _ => None,
                    },
                    on_click: Some(Box::new(move |ctx, _, _| ctx.dispatch_typed_action(action))),
                    ..button::Options::default(appearance)
                },
            },
        )
    }
}

impl View for LlmEditor {
    fn ui_name() -> &'static str {
        "LlmEditor"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let accent = appearance.theme().accent().into_solid();
        let (font, size, text, muted, border) = (
            palette.font,
            palette.size,
            palette.text,
            palette.muted,
            palette.border,
        );
        let heading = |label: &str| {
            Container::new(
                Text::new_inline(label.to_owned(), font, size - 3.)
                    .with_color(muted)
                    .finish(),
            )
            .with_margin_top(10.)
            .with_margin_bottom(3.)
            .finish()
        };
        let field = |editor: &ViewHandle<EditorView>| {
            Container::new(ChildView::new(editor).finish())
                .with_horizontal_padding(6.)
                .with_vertical_padding(3.)
                .with_border(Border::all(1.).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish()
        };
        let choice = |state: &MouseStateHandle, label: &str, on: bool, action: LlmEditorAction| {
            let label = label.to_owned();
            Hoverable::new(state.clone(), move |mouse| {
                let mut container = Container::new(
                    Text::new_inline(label.clone(), font, size - 2.)
                        .with_color(if on { ColorU::white() } else { text })
                        .finish(),
                )
                .with_horizontal_padding(8.)
                .with_vertical_padding(3.)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                if on {
                    container = container.with_background_color(accent);
                } else if mouse.is_hovered() {
                    container = container.with_background_color(fade(text, 0.08));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action))
            .finish()
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Text::new_inline("Language model".to_owned(), font, size)
                    .with_color(text)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_child(
                Container::new(
                    Text::new(
                        "Names the chat's topics better than keywords do.",
                        font,
                        size - 3.,
                    )
                    .with_color(muted)
                    .finish(),
                )
                .with_margin_top(4.)
                .finish(),
            )
            .with_child(heading("Protocol"))
            .with_child(
                Flex::row()
                    .with_spacing(4.)
                    .with_child(choice(
                        &self.states[0],
                        "None",
                        self.protocol.is_none(),
                        LlmEditorAction::Protocol(None),
                    ))
                    .with_child(choice(
                        &self.states[1],
                        "OpenAI-compatible",
                        self.protocol == Some(Protocol::OpenAi),
                        LlmEditorAction::Protocol(Some(Protocol::OpenAi)),
                    ))
                    .with_child(choice(
                        &self.states[2],
                        "Anthropic",
                        self.protocol == Some(Protocol::Anthropic),
                        LlmEditorAction::Protocol(Some(Protocol::Anthropic)),
                    ))
                    .finish(),
            );
        if self.protocol.is_some() {
            column.add_child(heading("URL"));
            column.add_child(field(&self.url));
            column.add_child(heading("Model"));
            column.add_child(field(&self.model));
            column.add_child(heading("API key"));
            column.add_child(field(&self.key));
            column.add_child(heading("Tasks"));
            let checkbox =
                |state: &MouseStateHandle, label: &str, on: bool, action: LlmEditorAction| {
                    let label = label.to_owned();
                    Hoverable::new(state.clone(), move |_| {
                        let mut tick = Container::new(Empty::new().finish())
                            .with_border(Border::all(1.).with_border_color(if on {
                                accent
                            } else {
                                muted
                            }))
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.)));
                        if on {
                            tick = tick.with_background_color(accent);
                        }
                        Container::new(
                            Flex::row()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_spacing(6.)
                                .with_child(
                                    ConstrainedBox::new(tick.finish())
                                        .with_width(11.)
                                        .with_height(11.)
                                        .finish(),
                                )
                                .with_child(
                                    Text::new_inline(label.clone(), font, size - 2.)
                                        .with_color(text)
                                        .finish(),
                                )
                                .finish(),
                        )
                        .with_vertical_padding(2.)
                        .finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action))
                    .finish()
                };
            column.add_child(checkbox(
                &self.states[3],
                "Titles and topic names",
                self.tasks.titles,
                LlmEditorAction::ToggleTitles,
            ));
            column.add_child(checkbox(
                &self.states[4],
                "Labels, in chats with a label set",
                self.tasks.labels,
                LlmEditorAction::ToggleLabels,
            ));
            column.add_child(checkbox(
                &self.states[5],
                "Topic segments and grouping (a strong model)",
                self.tasks.segments,
                LlmEditorAction::ToggleSegments,
            ));
            column.add_child(
                Container::new(
                    Text::new(PRIVACY, font, size - 3.)
                        .with_color(muted)
                        .finish(),
                )
                .with_margin_top(10.)
                .finish(),
            );
        }
        let buttons = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.)
            .with_child(Expanded::new(1., Empty::new().finish()).finish())
            .with_child(self.button(
                &self.cancel,
                "Cancel",
                false,
                LlmEditorAction::Cancel,
                appearance,
            ))
            .with_child(self.button(&self.save, "Save", true, LlmEditorAction::Save, appearance))
            .finish();
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(column.finish())
                    .with_uniform_padding(12.)
                    .finish(),
            )
            .with_child(
                Container::new(buttons)
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(8.)
                    .with_border(Border::top(1.).with_border_color(border))
                    .finish(),
            )
            .finish()
    }
}

impl TypedActionView for LlmEditor {
    type Action = LlmEditorAction;

    fn handle_action(&mut self, action: &LlmEditorAction, ctx: &mut ViewContext<Self>) {
        match action {
            LlmEditorAction::Protocol(protocol) => {
                if *protocol != self.protocol {
                    self.protocol = *protocol;
                    self.placeholders(ctx);
                    if protocol.is_some() {
                        ctx.focus(&self.url);
                    }
                }
            }
            LlmEditorAction::ToggleTitles => self.tasks.titles = !self.tasks.titles,
            LlmEditorAction::ToggleLabels => self.tasks.labels = !self.tasks.labels,
            LlmEditorAction::ToggleSegments => self.tasks.segments = !self.tasks.segments,
            LlmEditorAction::Save => self.save(ctx),
            LlmEditorAction::Cancel => ctx.emit(LlmEditorEvent::Cancel),
        }
        ctx.notify();
    }
}
