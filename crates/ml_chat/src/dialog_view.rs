// SPDX-License-Identifier: AGPL-3.0-only

//! An integration's interactive dialog (M7 step 6, WebApp.md §17): the form an `open_dialog`
//! event asks for, over the window. Text fields are editors; `select` and `radio` list their
//! options (a filter field above long lists, and for users or chats from the store); `bool`
//! is a checkbox. Submit checks the values (`dialog_form`) and hands them to the root view,
//! which sends them; the server's errors come back per field or for the whole form.

use std::cell::RefCell;
use std::collections::HashMap;

use ml_editor::{
    EditorOptions, EditorView, EnterAction, EnterSettings, Event as EditorEvent,
    SingleLineEditorOptions, TextOptions,
};
use mm_model::{ChannelType, DialogElement, DialogOption, OpenDialogRequest};
use mm_store::Store;
use serde_json::{Map, Value};
use ui_components::{Component as _, Options as _, button, dialog};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Border, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CornerRadius, CrossAxisAlignment, Flex, Hoverable, MainAxisAlignment, MainAxisSize,
    MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::chats_view::fade;
use crate::dialog_form::{self, FieldValue};

const WIDTH: f32 = 560.;
const MAX_BODY_HEIGHT: f32 = 520.;
/// Lists longer than this get a filter field and show this many matches.
const SHORT_LIST: usize = 6;

struct Field {
    element: DialogElement,
    /// The text of `text` and `textarea`, or the filter of a long `select`.
    editor: Option<ViewHandle<EditorView>>,
    value: FieldValue,
    options: Vec<DialogOption>,
    error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialogAction {
    Toggle(usize),
    Choose(usize, String),
    Submit,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialogEvent {
    /// The values checked out: send them.
    Submit(Map<String, Value>),
    Cancel,
}

pub struct InteractiveDialog {
    request: Box<OpenDialogRequest>,
    fields: Vec<Field>,
    /// The server's message for the whole form, or why sending failed.
    error: Option<String>,
    submitting: bool,
    frame: dialog::Dialog,
    submit_button: button::Button,
    cancel_button: button::Button,
    states: RefCell<HashMap<String, MouseStateHandle>>,
    scroll: ClippedScrollStateHandle,
}

impl InteractiveDialog {
    pub fn new(
        request: Box<OpenDialogRequest>,
        store: &Store,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        // `channels` lists the team of the dialog's chat (as the webapp's current team); all
        // my teams for a DM or GM.
        let team = store
            .channels
            .get(&mm_model::ChannelId::from(request.channel_id.as_str()))
            .map(|channel| channel.team_id.clone())
            .filter(|team| !team.as_str().is_empty());
        let fields = request
            .dialog
            .elements
            .iter()
            .enumerate()
            .map(|(index, element)| {
                let options = match element.data_source.as_str() {
                    "users" => user_options(store),
                    "channels" => channel_options(store, team.as_ref()),
                    _ => element.options.clone(),
                };
                let editor = match element.element_type.as_str() {
                    "text" | "textarea" => Some(text_editor(index, element, ctx)),
                    "select" if options.len() > SHORT_LIST => {
                        Some(filter_editor(index, element, ctx))
                    }
                    _ => None,
                };
                Field {
                    value: FieldValue::initial(element),
                    element: element.clone(),
                    editor,
                    options,
                    error: None,
                }
            })
            .collect();
        Self {
            request,
            fields,
            error: None,
            submitting: false,
            frame: Default::default(),
            submit_button: Default::default(),
            cancel_button: Default::default(),
            states: RefCell::new(HashMap::new()),
            scroll: ClippedScrollStateHandle::default(),
        }
    }

    pub fn request(&self) -> &OpenDialogRequest {
        &self.request
    }

    /// The server's answer: errors by field and for the form (the dialog stays open).
    pub fn show_errors(
        &mut self,
        error: Option<String>,
        errors: &HashMap<String, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.submitting = false;
        self.error = error.filter(|error| !error.is_empty());
        for field in &mut self.fields {
            field.error = errors.get(&field.element.name).cloned();
        }
        ctx.notify();
    }

    fn submit(&mut self, ctx: &mut ViewContext<Self>) {
        if self.submitting {
            return;
        }
        let values: HashMap<String, FieldValue> = self
            .fields
            .iter()
            .map(|field| {
                let value = match (&field.value, &field.editor) {
                    (FieldValue::Text(_), Some(editor)) => {
                        FieldValue::Text(editor.as_ref(ctx).buffer_text(ctx))
                    }
                    (value, _) => value.clone(),
                };
                (field.element.name.clone(), value)
            })
            .collect();
        let elements: Vec<DialogElement> = self
            .fields
            .iter()
            .map(|field| field.element.clone())
            .collect();
        match dialog_form::submission(&elements, &values) {
            Ok(submission) => {
                self.error = None;
                for field in &mut self.fields {
                    field.error = None;
                }
                self.submitting = true;
                ctx.emit(DialogEvent::Submit(submission));
            }
            Err(errors) => self.show_errors(None, &errors, ctx),
        }
        ctx.notify();
    }

    fn state(&self, key: String) -> MouseStateHandle {
        self.states.borrow_mut().entry(key).or_default().clone()
    }

    fn render_field(&self, index: usize, field: &Field, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let muted = theme.sub_text_color(theme.surface_1()).into_solid();
        let accent = theme.accent().into_solid();
        let error_color = theme.chat().error_text;
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);
        let mut label = field.element.display_name.clone();
        if field.element.optional {
            label.push_str(" (optional)");
        }
        if field.element.element_type != "bool" {
            column.add_child(
                Text::new_inline(label.clone(), font, size)
                    .with_color(text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            );
        }
        let boxed = |child: Box<dyn Element>| {
            Container::new(child)
                .with_horizontal_padding(8.)
                .with_vertical_padding(6.)
                .with_border(Border::all(1.).with_border_color(if field.error.is_some() {
                    error_color
                } else {
                    fade(text, 0.25)
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish()
        };
        match (&field.value, field.element.element_type.as_str()) {
            (FieldValue::Text(_), kind) => {
                if let Some(editor) = &field.editor {
                    let editor = ChildView::new(editor).finish();
                    column.add_child(boxed(if kind == "textarea" {
                        ConstrainedBox::new(editor)
                            .with_min_height(60.)
                            .with_max_height(160.)
                            .finish()
                    } else {
                        editor
                    }));
                }
            }
            (FieldValue::Bool(on), _) => {
                let on = *on;
                let line = field.element.placeholder_or(&label);
                column.add_child(
                    Hoverable::new(self.state(format!("bool:{index}")), move |_| {
                        // A drawn box: the fonts don't all have ☐ and ☑.
                        let mut check = Container::new(warpui::elements::Empty::new().finish())
                            .with_border(Border::all(1.5).with_border_color(if on {
                                accent
                            } else {
                                fade(text, 0.5)
                            }))
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)));
                        if on {
                            check = check.with_background_color(accent);
                        }
                        Flex::row()
                            .with_spacing(8.)
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_child(
                                ConstrainedBox::new(check.finish())
                                    .with_width(14.)
                                    .with_height(14.)
                                    .finish(),
                            )
                            .with_child(
                                Text::new_inline(line.clone(), font, size)
                                    .with_color(text)
                                    .finish(),
                            )
                            .finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(DialogAction::Toggle(index))
                    })
                    .finish(),
                );
            }
            (FieldValue::Choice(chosen), kind) => {
                let filter = field
                    .editor
                    .as_ref()
                    .map(|editor| editor.as_ref(app).buffer_text(app).to_lowercase())
                    .unwrap_or_default();
                if let Some(editor) = &field.editor {
                    column.add_child(boxed(ChildView::new(editor).finish()));
                }
                if let Some(chosen) = chosen
                    && field.editor.is_some()
                {
                    let name = field
                        .options
                        .iter()
                        .find(|option| option.value == *chosen)
                        .map_or(chosen.as_str(), |option| option.text.as_str());
                    column.add_child(
                        Text::new_inline(format!("Selected: {name}"), font, size - 1.)
                            .with_color(muted)
                            .finish(),
                    );
                }
                let shown: Vec<&DialogOption> = field
                    .options
                    .iter()
                    .filter(|option| {
                        filter.is_empty() || option.text.to_lowercase().contains(&filter)
                    })
                    .take(if field.editor.is_some() {
                        SHORT_LIST
                    } else {
                        usize::MAX
                    })
                    .collect();
                if shown.is_empty() {
                    column.add_child(
                        Text::new_inline("Nothing matches.", font, size - 1.)
                            .with_color(muted)
                            .finish(),
                    );
                }
                for option in shown {
                    let selected = chosen.as_deref() == Some(option.value.as_str());
                    // Radio buttons get their circle; a select shows its choice by the highlight.
                    let mark = match (kind, selected) {
                        ("radio", true) => "●  ",
                        ("radio", false) => "○  ",
                        _ => "",
                    };
                    let line = format!("{mark}{}", option.text);
                    let value = option.value.clone();
                    column.add_child(
                        Hoverable::new(
                            self.state(format!("option:{index}:{}", option.value)),
                            move |hover| {
                                let mut row = Container::new(
                                    Text::new_inline(line.clone(), font, size)
                                        .with_color(text)
                                        .finish(),
                                )
                                .with_horizontal_padding(6.)
                                .with_vertical_padding(3.)
                                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                                if selected {
                                    row = row.with_background_color(fade(accent, 0.14));
                                } else if hover.is_hovered() {
                                    row = row.with_background_color(fade(text, 0.06));
                                }
                                row.finish()
                            },
                        )
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(DialogAction::Choose(index, value.clone()))
                        })
                        .finish(),
                    );
                }
            }
        }
        if let Some(error) = &field.error {
            column.add_child(
                Text::new(error.clone(), font, size - 1.)
                    .with_color(error_color)
                    .finish(),
            );
        } else if !field.element.help_text.is_empty() {
            column.add_child(
                Text::new(field.element.help_text.clone(), font, size - 1.)
                    .with_color(muted)
                    .finish(),
            );
        }
        column.finish()
    }
}

trait PlaceholderOr {
    fn placeholder_or(&self, fallback: &str) -> String;
}

impl PlaceholderOr for DialogElement {
    /// A checkbox's text: its placeholder (the webapp shows it beside the box), else its name.
    fn placeholder_or(&self, fallback: &str) -> String {
        if self.placeholder.is_empty() {
            fallback.to_owned()
        } else {
            self.placeholder.clone()
        }
    }
}

/// Active users for a `users` select: `@username` and the full name; the value is the id.
fn user_options(store: &Store) -> Vec<DialogOption> {
    let mut options: Vec<DialogOption> = store
        .users
        .values()
        .filter(|user| user.delete_at == 0)
        .map(|user| {
            let name = mm_store::full_name(user);
            DialogOption {
                text: if name.is_empty() {
                    format!("@{}", user.username)
                } else {
                    format!("@{} ({name})", user.username)
                },
                value: user.id.to_string(),
            }
        })
        .collect();
    options.sort_by_key(|option| option.text.to_lowercase());
    options
}

/// My open and private channels for a `channels` select (of `team`, when there is one); the
/// value is the id.
fn channel_options(store: &Store, team: Option<&mm_model::TeamId>) -> Vec<DialogOption> {
    let mut options: Vec<DialogOption> = store
        .channels
        .values()
        .filter(|channel| {
            matches!(
                channel.channel_type,
                ChannelType::Open | ChannelType::Private
            ) && team.is_none_or(|team| channel.team_id == *team)
                && channel.delete_at == 0
                && store.channel_members.contains_key(&channel.id)
        })
        .map(|channel| DialogOption {
            text: channel.display_name.clone(),
            value: channel.id.to_string(),
        })
        .collect();
    options.sort_by_key(|option| option.text.to_lowercase());
    options
}

fn text_editor(
    index: usize,
    element: &DialogElement,
    ctx: &mut ViewContext<InteractiveDialog>,
) -> ViewHandle<EditorView> {
    let appearance = Appearance::as_ref(ctx);
    let multi_line = element.element_type == "textarea";
    let editor = if multi_line {
        let options = EditorOptions {
            text: TextOptions::ui_text(None, appearance),
            autogrow: true,
            soft_wrap: true,
            enter_settings: EnterSettings {
                enter: EnterAction::InsertNewLineIfMultiLine,
                ctrl_enter: EnterAction::Emit,
                shift_enter: EnterAction::InsertNewLineIfMultiLine,
                alt_enter: EnterAction::InsertNewLineIfMultiLine,
            },
            ..EditorOptions::default()
        };
        ctx.add_typed_action_view(|ctx| EditorView::new(options, ctx))
    } else {
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_text(None, appearance),
            ..Default::default()
        };
        ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx))
    };
    let (default, placeholder) = (element.default.clone(), element.placeholder.clone());
    editor.update(ctx, |editor, ctx| {
        if !default.is_empty() {
            editor.set_buffer_text(&default, ctx);
        }
        if !placeholder.is_empty() {
            editor.set_placeholder_text(placeholder, ctx);
        }
    });
    ctx.subscribe_to_view(&editor, move |me, _, event, ctx| match event {
        EditorEvent::Enter | EditorEvent::CtrlEnter | EditorEvent::CmdEnter => me.submit(ctx),
        EditorEvent::Escape => ctx.emit(DialogEvent::Cancel),
        EditorEvent::Edited(_)
            if me
                .fields
                .get(index)
                .is_some_and(|field| field.error.is_some()) =>
        {
            me.fields[index].error = None;
            ctx.notify();
        }
        _ => {}
    });
    editor
}

fn filter_editor(
    _index: usize,
    element: &DialogElement,
    ctx: &mut ViewContext<InteractiveDialog>,
) -> ViewHandle<EditorView> {
    let options = SingleLineEditorOptions {
        text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
        ..Default::default()
    };
    let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
    let placeholder = if element.placeholder.is_empty() {
        "Type to filter".to_owned()
    } else {
        element.placeholder.clone()
    };
    editor.update(ctx, |editor, ctx| {
        editor.set_placeholder_text(placeholder, ctx)
    });
    ctx.subscribe_to_view(&editor, |me, _, event, ctx| match event {
        EditorEvent::Edited(_) => ctx.notify(),
        EditorEvent::Enter => me.submit(ctx),
        EditorEvent::Escape => ctx.emit(DialogEvent::Cancel),
        _ => {}
    });
    editor
}

impl Entity for InteractiveDialog {
    type Event = DialogEvent;
}

impl View for InteractiveDialog {
    fn ui_name() -> &'static str {
        "InteractiveDialog"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused()
            && let Some(editor) = self.fields.iter().find_map(|field| field.editor.clone())
        {
            ctx.focus(&editor);
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(14.);
        if !self.request.dialog.introduction_text.is_empty() {
            body.add_child(
                Text::new(self.request.dialog.introduction_text.clone(), font, size)
                    .with_color(text)
                    .finish(),
            );
        }
        if let Some(error) = &self.error {
            body.add_child(
                Text::new(error.clone(), font, size)
                    .with_color(theme.chat().error_text)
                    .finish(),
            );
        }
        for (index, field) in self.fields.iter().enumerate() {
            body.add_child(self.render_field(index, field, app));
        }
        let scroll_color = fade(text, 0.3);
        let body = ConstrainedBox::new(
            ClippedScrollable::vertical(
                self.scroll.clone(),
                Container::new(body.finish())
                    .with_horizontal_padding(dialog::HORIZONTAL_PADDING)
                    .with_padding_bottom(dialog::BASE_PADDING)
                    .finish(),
                warpui::elements::ScrollbarWidth::Auto,
                scroll_color.into(),
                fade(text, 0.45).into(),
                warpui::elements::Fill::None,
            )
            .finish(),
        )
        .with_max_height(MAX_BODY_HEIGHT)
        .finish();
        let submit_label = if self.request.dialog.submit_label.is_empty() {
            "Submit".to_owned()
        } else {
            self.request.dialog.submit_label.clone()
        };
        let buttons = vec![
            self.cancel_button.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Cancel".into()),
                    theme: &button::themes::Secondary,
                    options: button::Options {
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(DialogAction::Cancel)
                        })),
                        // ReportedIssues.md UI-002
                        tooltip: Some(
                            button::Tooltip::plain("Close the dialog without sending it")
                                .with_keys(warpui::keymap::Keystroke::parse("escape").ok()),
                        ),
                        ..button::Options::default(appearance)
                    },
                },
            ),
            self.submit_button.render(
                appearance,
                button::Params {
                    content: button::Content::Label(submit_label.into()),
                    theme: &button::themes::Primary,
                    options: button::Options {
                        disabled: self.submitting,
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(DialogAction::Submit)
                        })),
                        tooltip: Some(
                            button::Tooltip::plain("Send the answers to the integration")
                                .with_keys(warpui::keymap::Keystroke::parse("enter").ok()),
                        ),
                        ..button::Options::default(appearance)
                    },
                },
            ),
        ];
        let footer = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_spacing(8.)
            .with_children(buttons)
            .finish();
        let title = if self.request.dialog.title.is_empty() {
            "Dialog".to_owned()
        } else {
            self.request.dialog.title.clone()
        };
        self.frame.render(
            appearance,
            dialog::Params {
                title: title.into(),
                content: Box::new(move |_: &Appearance| body),
                options: dialog::Options {
                    width: Some(WIDTH),
                    on_dismiss: Some(std::sync::Arc::new(|ctx, _| {
                        ctx.dispatch_typed_action(DialogAction::Cancel)
                    })),
                    dismiss_keystroke: None,
                    footer: Some(Box::new(move |_: &Appearance| footer)),
                },
            },
        )
    }
}

impl TypedActionView for InteractiveDialog {
    type Action = DialogAction;

    fn handle_action(&mut self, action: &DialogAction, ctx: &mut ViewContext<Self>) {
        match action {
            DialogAction::Toggle(index) => {
                if let Some(field) = self.fields.get_mut(*index)
                    && let FieldValue::Bool(on) = &mut field.value
                {
                    *on = !*on;
                    field.error = None;
                }
            }
            DialogAction::Choose(index, value) => {
                if let Some(field) = self.fields.get_mut(*index) {
                    field.value = FieldValue::Choice(Some(value.clone()));
                    field.error = None;
                }
            }
            DialogAction::Submit => self.submit(ctx),
            DialogAction::Cancel => ctx.emit(DialogEvent::Cancel),
        }
        ctx.notify();
    }
}
