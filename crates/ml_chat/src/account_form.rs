// SPDX-License-Identifier: AGPL-3.0-only

//! A small form shown in place of a Settings page (M9 step 7c): a title, a note, labelled
//! fields (passwords hidden), a line for what's wrong, and Cancel and the action. The
//! Mattermost account's changes that need more than one value use it: a new email with the
//! current password, later the password, the MFA code and a token's name. Laid out as the
//! language model's editor (`llm_editor.rs`).

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use ui_components::{Component as _, Options as _, button};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Border, ChildView, Container, CornerRadius, CrossAxisAlignment, Empty, Expanded, Flex,
    MainAxisSize, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::message::Palette;

/// One field of the form.
pub struct Field {
    pub label: &'static str,
    pub password: bool,
    pub text: String,
}

impl Field {
    pub fn text(label: &'static str, text: impl Into<String>) -> Self {
        Self {
            label,
            password: false,
            text: text.into(),
        }
    }

    pub fn password(label: &'static str) -> Self {
        Self {
            label,
            password: true,
            text: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountFormAction {
    Submit,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountFormEvent {
    /// The fields' texts, in order.
    Submit(Vec<String>),
    Cancel,
}

pub struct AccountForm {
    title: &'static str,
    note: String,
    action: &'static str,
    labels: Vec<&'static str>,
    fields: Vec<ViewHandle<EditorView>>,
    error: Option<String>,
    /// A picture above the fields, by its raw asset id (the MFA secret's QR code).
    image: Option<String>,
    submit: button::Button,
    cancel: button::Button,
}

impl Entity for AccountForm {
    type Event = AccountFormEvent;
}

impl AccountForm {
    pub fn new(
        title: &'static str,
        note: impl Into<String>,
        action: &'static str,
        fields: Vec<Field>,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let labels = fields.iter().map(|field| field.label).collect();
        let count = fields.len();
        let fields = fields
            .into_iter()
            .enumerate()
            .map(|(index, field)| {
                let options = SingleLineEditorOptions {
                    text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
                    is_password: field.password,
                    ..Default::default()
                };
                let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
                editor.update(ctx, |editor, ctx| {
                    editor.system_reset_buffer_text(&field.text, ctx)
                });
                // Enter moves to the next field; in the last one it submits.
                ctx.subscribe_to_view(&editor, move |me, _, event, ctx| match event {
                    EditorEvent::Enter if index + 1 < count => {
                        if let Some(next) = me.fields.get(index + 1) {
                            ctx.focus(next);
                        }
                    }
                    EditorEvent::Enter => me.submit(ctx),
                    EditorEvent::Escape => ctx.emit(AccountFormEvent::Cancel),
                    _ => {}
                });
                editor
            })
            .collect();
        Self {
            title,
            note: note.into(),
            action,
            labels,
            fields,
            error: None,
            image: None,
            submit: button::Button::default(),
            cancel: button::Button::default(),
        }
    }

    /// The first field gets the keyboard.
    pub fn focus(&self, ctx: &mut ViewContext<Self>) {
        if let Some(field) = self.fields.first() {
            ctx.focus(field);
        }
    }

    pub fn set_note(&mut self, note: impl Into<String>, ctx: &mut ViewContext<Self>) {
        self.note = note.into();
        ctx.notify();
    }

    /// A picture above the fields: a raw asset already in the asset cache.
    pub fn set_image(&mut self, asset_id: Option<String>, ctx: &mut ViewContext<Self>) {
        self.image = asset_id;
        ctx.notify();
    }

    pub fn image(&self) -> Option<&str> {
        self.image.as_deref()
    }

    /// What's wrong, under the fields (`None`: nothing).
    pub fn set_error(&mut self, error: Option<String>, ctx: &mut ViewContext<Self>) {
        self.error = error;
        ctx.notify();
    }

    pub fn texts(&self, app: &AppContext) -> Vec<String> {
        self.fields
            .iter()
            .map(|field| field.as_ref(app).buffer_text(app))
            .collect()
    }

    fn submit(&mut self, ctx: &mut ViewContext<Self>) {
        let texts = self.texts(ctx);
        ctx.emit(AccountFormEvent::Submit(texts));
    }

    fn button(
        &self,
        button: &button::Button,
        label: &str,
        primary: bool,
        action: AccountFormAction,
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
                    on_click: Some(Box::new(move |ctx, _, _| ctx.dispatch_typed_action(action))),
                    // what a click does and its key (ReportedIssues.md UI-002)
                    tooltip: Some(match action {
                        AccountFormAction::Cancel => {
                            button::Tooltip::plain("Close without changing anything")
                                .with_keys(warpui::keymap::Keystroke::parse("escape").ok())
                        }
                        AccountFormAction::Submit => button::Tooltip::plain(self.action)
                            .with_keys(warpui::keymap::Keystroke::parse("enter").ok()),
                    }),
                    ..button::Options::default(appearance)
                },
            },
        )
    }
}

impl View for AccountForm {
    fn ui_name() -> &'static str {
        "AccountForm"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let error_color = appearance.theme().chat().error_text;
        let (font, size, text, muted, border) = (
            palette.font,
            palette.size,
            palette.text,
            palette.muted,
            palette.border,
        );
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Text::new_inline(self.title.to_owned(), font, size)
                    .with_color(text)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            );
        if !self.note.is_empty() {
            column.add_child(
                Container::new(
                    Text::new(self.note.clone(), font, size - 3.)
                        .with_color(muted)
                        .finish(),
                )
                .with_margin_top(4.)
                .finish(),
            );
        }
        if let Some(id) = &self.image {
            use warpui::assets::asset_cache::AssetSource;
            use warpui::elements::{CacheOption, ConstrainedBox, Image};
            column.add_child(
                Container::new(
                    ConstrainedBox::new(
                        Image::new(AssetSource::Raw { id: id.clone() }, CacheOption::BySize)
                            .finish(),
                    )
                    .with_width(180.)
                    .with_height(180.)
                    .finish(),
                )
                .with_margin_top(10.)
                .finish(),
            );
        }
        for (label, field) in self.labels.iter().zip(&self.fields) {
            column.add_child(
                Container::new(
                    Text::new_inline((*label).to_owned(), font, size - 3.)
                        .with_color(muted)
                        .finish(),
                )
                .with_margin_top(10.)
                .with_margin_bottom(3.)
                .finish(),
            );
            column.add_child(
                Container::new(ChildView::new(field).finish())
                    .with_horizontal_padding(6.)
                    .with_vertical_padding(3.)
                    .with_border(Border::all(1.).with_border_color(border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
            );
        }
        if let Some(error) = &self.error {
            column.add_child(
                Container::new(
                    Text::new(error.clone(), font, size - 2.)
                        .with_color(error_color)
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
                AccountFormAction::Cancel,
                appearance,
            ))
            .with_child(self.button(
                &self.submit,
                self.action,
                true,
                AccountFormAction::Submit,
                appearance,
            ))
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

impl TypedActionView for AccountForm {
    type Action = AccountFormAction;

    fn handle_action(&mut self, action: &AccountFormAction, ctx: &mut ViewContext<Self>) {
        match action {
            AccountFormAction::Submit => self.submit(ctx),
            AccountFormAction::Cancel => ctx.emit(AccountFormEvent::Cancel),
        }
    }
}

#[cfg(test)]
#[path = "account_form_tests.rs"]
mod tests;
