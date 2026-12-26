// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/themes/theme_creator_body.rs` and
// `app/src/themes/theme_creator_modal.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! "Create new theme from image" (M9 step 6, Warp's theme creator): pick an image, name the
//! theme, choose its background from the image's five colours, then Create theme. The theme
//! shows on the whole window while it is made. Create theme copies the image and writes the
//! theme's YAML into the themes directory, and makes it the theme.
//!
//! The host shows the dialog over the window and closes it on [`ThemeCreatorEvent::Close`].
//! Warp shows errors as toasts; here they show in the dialog.

use std::path::PathBuf;

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use ui_components::{Component as _, Options as _, button, dialog};
use warp_core::paths::themes_dir;
use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment,
    DispatchEventResult, EventHandler, Flex, MainAxisAlignment, MainAxisSize, ParentElement,
    Radius, Rect, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::{FixedBinding, Keystroke};
use warpui::platform::file_picker::{FilePickerConfiguration, FileType};
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::appearance::{Appearance, AppearanceManager};
use crate::theme::WarpThemeConfig;
use crate::theme_chooser::{ThemeChooserMode, save_theme_choice};
use crate::theme_creator::ImageThemeOptions;
use crate::theme_files;

const TITLE: &str = "Create new theme from image";
const SUBHEADER: &str =
    "Automatically generate a theme based on extracted colors from an image (.png, .jpg).";
const WIDTH: f32 = 600.;
const SWATCH_WIDTH: f32 = 110.;
const SWATCH_HEIGHT: f32 = 40.;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    app.register_fixed_bindings([FixedBinding::new(
        "escape",
        ThemeCreatorAction::Cancel,
        id!("ThemeCreatorDialog"),
    )]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageState {
    Empty,
    /// The file picker is open.
    Selecting,
    /// The image's colours are being found.
    Reading,
    Ready,
}

impl ImageState {
    fn button_label(self) -> &'static str {
        match self {
            ImageState::Empty => "Select an image",
            ImageState::Selecting => "Selecting image...",
            ImageState::Reading => "Reading the image...",
            ImageState::Ready => "Select a new image",
        }
    }
}

#[derive(Clone, Debug)]
pub enum ThemeCreatorAction {
    Create,
    OpenFilePicker,
    ImageSelected(PathBuf),
    FilePickerCancelled,
    SetBackgroundColor(usize),
    Cancel,
}

#[derive(Clone, Debug)]
pub enum ThemeCreatorEvent {
    /// Cancelled, or the theme was made (it is the theme now).
    Close,
}

#[derive(Default)]
struct Buttons {
    image: button::Button,
    cancel: button::Button,
    create: button::Button,
}

pub struct ThemeCreatorDialog {
    frame: dialog::Dialog,
    buttons: Buttons,
    editor: ViewHandle<EditorView>,
    options: Option<ImageThemeOptions>,
    image_state: ImageState,
    error: Option<String>,
    /// Which theme setting the new theme goes to.
    mode: ThemeChooserMode,
}

impl ThemeCreatorDialog {
    pub fn new(mode: ThemeChooserMode, ctx: &mut ViewContext<Self>) -> Self {
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
            ..Default::default()
        };
        let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
        ctx.subscribe_to_view(&editor, |me, _, event, ctx| {
            me.handle_editor_event(event, ctx)
        });
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        Self {
            frame: Default::default(),
            buttons: Default::default(),
            editor,
            options: None,
            image_state: ImageState::Empty,
            error: None,
            mode,
        }
    }

    pub fn image_state(&self) -> ImageState {
        self.image_state
    }

    pub fn options(&self) -> Option<&ImageThemeOptions> {
        self.options.as_ref()
    }

    fn handle_editor_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Edited(_) => {
                if let Some(options) = &mut self.options {
                    options.set_name(self.editor.as_ref(ctx).buffer_text(ctx));
                    self.error = None;
                    self.preview(ctx);
                }
            }
            EditorEvent::Enter => self.create_theme(ctx),
            EditorEvent::Escape => self.cancel(ctx),
            _ => {}
        }
        ctx.notify();
    }

    /// Shows the theme as it stands on the whole window.
    fn preview(&self, ctx: &mut ViewContext<Self>) {
        if let Some(options) = &self.options {
            let theme = options.theme();
            AppearanceManager::handle(ctx)
                .update(ctx, |manager, ctx| manager.set_preview_theme(theme, ctx));
        }
    }

    fn close(&mut self, ctx: &mut ViewContext<Self>) {
        AppearanceManager::handle(ctx).update(ctx, |manager, ctx| manager.clear_preview_theme(ctx));
        self.options = None;
        self.image_state = ImageState::Empty;
        ctx.emit(ThemeCreatorEvent::Close);
    }

    pub fn cancel(&mut self, ctx: &mut ViewContext<Self>) {
        self.close(ctx);
    }

    fn open_file_picker(&mut self, ctx: &mut ViewContext<Self>) {
        if matches!(
            self.image_state,
            ImageState::Selecting | ImageState::Reading
        ) {
            return;
        }
        self.image_state = ImageState::Selecting;
        self.error = None;
        ctx.notify();
        ctx.open_file_picker(
            |result, ctx| {
                let Some(me) = ctx.handle().upgrade(ctx) else {
                    return;
                };
                me.update(ctx, |me, ctx| match result {
                    Ok(paths) => match paths.into_iter().next() {
                        Some(path) => me.set_theme_from_image_path(PathBuf::from(path), ctx),
                        None => me.handle_file_picker_cancelled(ctx),
                    },
                    Err(error) => {
                        me.error = Some(format!("{error}"));
                        me.handle_file_picker_cancelled(ctx);
                    }
                });
            },
            FilePickerConfiguration::new().set_allowed_file_types(vec![FileType::Image]),
        );
    }

    fn handle_file_picker_cancelled(&mut self, ctx: &mut ViewContext<Self>) {
        self.image_state = if self.options.is_some() {
            ImageState::Ready
        } else {
            ImageState::Empty
        };
        ctx.notify();
    }

    pub fn set_theme_from_image_path(&mut self, path: PathBuf, ctx: &mut ViewContext<Self>) {
        let file_stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        self.image_state = ImageState::Reading;
        ctx.notify();
        let name = file_stem.clone();
        let _ = ctx.spawn(
            async move { ImageThemeOptions::new(name, path) },
            move |me, options, ctx| {
                match options {
                    Ok(options) => {
                        me.options = Some(options);
                        me.editor.update(ctx, |editor, ctx| {
                            editor.set_buffer_text(&file_stem, ctx);
                        });
                        me.image_state = ImageState::Ready;
                        me.error = None;
                        me.preview(ctx);
                    }
                    Err(error) => {
                        me.error = Some(format!(
                            "Failed to process selected image due to error: {error}. Please try \
                             again with a different image."
                        ));
                        me.handle_file_picker_cancelled(ctx);
                    }
                }
                ctx.notify();
            },
        );
    }

    fn set_background_color(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if let Some(options) = &mut self.options {
            options.set_chosen_bg_color_index(index);
            self.preview(ctx);
        }
        ctx.notify();
    }

    /// Copies the image and writes the theme into the themes directory, makes it the theme and
    /// closes.
    pub fn create_theme(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(options) = self.options.clone() else {
            return;
        };
        let name = options.name().trim().to_owned();
        if name.is_empty() {
            self.error = Some("Give the theme a name.".to_owned());
            ctx.notify();
            return;
        }
        let taken = AppearanceManager::as_ref(ctx).theme_names();
        if theme_files::unique_name(&name, &taken) != name {
            self.error = Some(format!(
                "A theme called {name} exists already. Choose another name."
            ));
            ctx.notify();
            return;
        }
        let dir = themes_dir();
        let result = (|| {
            let stem = theme_files::file_stem_for(&name);
            let path = theme_files::unique_path(&dir, &stem, "yaml");
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or(stem);
            let image = theme_files::copy_image(options.path(), &dir, &stem)?;
            let mut options = options.clone();
            options.set_name(name.clone());
            options.set_path(image);
            theme_files::write_theme(&options.theme(), &path, &dir)?;
            anyhow::Ok(path)
        })();
        match result {
            Ok(path) => {
                let kind = WarpThemeConfig::file_to_theme(name, path);
                AppearanceManager::handle(ctx).update(ctx, |manager, ctx| {
                    manager.clear_preview_theme(ctx);
                    manager.reload_themes(ctx);
                });
                save_theme_choice(self.mode, &kind, ctx);
                self.close(ctx);
            }
            Err(error) => {
                log::warn!("Couldn't create the theme: {error:#}");
                self.error = Some(format!("Couldn't create the theme: {error:#}"));
            }
        }
        ctx.notify();
    }

    fn render_body(&self, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = 14.;
        let text = theme.active_ui_text_color().into_solid();
        let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        body.add_child(Text::new(SUBHEADER, font, size).with_color(text).finish());
        let label = |label: &'static str| {
            Text::new_inline(label, font, size)
                .with_color(text)
                .with_style(Properties::default().weight(Weight::Bold))
                .finish()
        };

        if let Some(options) = &self.options {
            body.add_child(
                Container::new(label("Theme name"))
                    .with_margin_top(12.)
                    .finish(),
            );
            body.add_child(
                Container::new(
                    Container::new(ChildView::new(&self.editor).finish())
                        .with_horizontal_padding(10.)
                        .with_vertical_padding(8.)
                        .with_border(Border::all(1.).with_border_fill(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                        .finish(),
                )
                .with_margin_top(8.)
                .finish(),
            );
            body.add_child(
                Container::new(label("Background color"))
                    .with_margin_top(20.)
                    .finish(),
            );
            let mut color_row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
            let last = options.possible_bg_colors().len().saturating_sub(1);
            let outline = theme.main_text_color(theme.background()).into_solid();
            for (index, color) in options.possible_bg_colors().iter().enumerate() {
                // Add corner radius if the rect is the first or last one
                let corner_radius = if index == 0 {
                    CornerRadius::with_left(Radius::Pixels(8.))
                } else if index == last {
                    CornerRadius::with_right(Radius::Pixels(8.))
                } else {
                    CornerRadius::with_all(Radius::Pixels(0.))
                };
                // Add a border around the chosen background color
                let border_width = if index == options.chosen_bg_color_index() {
                    3.
                } else {
                    0.
                };
                color_row.add_child(
                    EventHandler::new(
                        ConstrainedBox::new(
                            Rect::new()
                                .with_background_color(*color)
                                .with_corner_radius(corner_radius)
                                .with_border(Border::all(border_width).with_border_color(outline))
                                .finish(),
                        )
                        .with_width(SWATCH_WIDTH)
                        .with_height(SWATCH_HEIGHT)
                        .finish(),
                    )
                    .on_left_mouse_down(move |ctx, _, _| {
                        ctx.dispatch_typed_action(ThemeCreatorAction::SetBackgroundColor(index));
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
                );
            }
            body.add_child(
                Container::new(color_row.finish())
                    .with_margin_top(8.)
                    .finish(),
            );
        }

        let busy = matches!(
            self.image_state,
            ImageState::Selecting | ImageState::Reading
        );
        let image_button = self.buttons.image.render(
            appearance,
            button::Params {
                content: button::Content::Label(self.image_state.button_label().into()),
                theme: if self.options.is_some() {
                    &button::themes::Secondary
                } else {
                    &button::themes::Primary
                },
                options: button::Options {
                    disabled: busy,
                    on_click: Some(Box::new(|ctx, _, _| {
                        ctx.dispatch_typed_action(ThemeCreatorAction::OpenFilePicker)
                    })),
                    // ReportedIssues.md UI-002
                    tooltip: Some(button::Tooltip::plain(
                        "Choose a PNG or JPEG image to take the colours from",
                    )),
                    ..button::Options::default(appearance)
                },
            },
        );
        body.add_child(
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_main_axis_alignment(MainAxisAlignment::Center)
                    .with_child(image_button)
                    .finish(),
            )
            .with_margin_top(20.)
            .finish(),
        );
        if let Some(error) = &self.error {
            body.add_child(
                Container::new(
                    Text::new(error.clone(), font, size)
                        .with_color(theme.chat().error_text)
                        .finish(),
                )
                .with_margin_top(12.)
                .finish(),
            );
        }
        Container::new(body.finish())
            .with_horizontal_padding(dialog::HORIZONTAL_PADDING)
            .with_padding_bottom(dialog::BASE_PADDING)
            .finish()
    }
}

impl Entity for ThemeCreatorDialog {
    type Event = ThemeCreatorEvent;
}

impl View for ThemeCreatorDialog {
    fn ui_name() -> &'static str {
        "ThemeCreatorDialog"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() && self.options.is_some() {
            ctx.focus(&self.editor);
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let body = self.render_body(appearance);
        let ready = self.options.is_some();
        let buttons = vec![
            self.buttons.cancel.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Cancel".into()),
                    theme: &button::themes::Secondary,
                    options: button::Options {
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(ThemeCreatorAction::Cancel)
                        })),
                        tooltip: Some(
                            button::Tooltip::plain("Close without making a theme")
                                .with_keys(Keystroke::parse("escape").ok()),
                        ),
                        ..button::Options::default(appearance)
                    },
                },
            ),
            self.buttons.create.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Create theme".into()),
                    theme: &button::themes::Primary,
                    options: button::Options {
                        disabled: !ready,
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(ThemeCreatorAction::Create)
                        })),
                        tooltip: Some(button::Tooltip::plain(
                            "Make the theme from the image's colours and use it",
                        )),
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
        self.frame.render(
            appearance,
            dialog::Params {
                title: TITLE.into(),
                content: Box::new(move |_: &Appearance| body),
                options: dialog::Options {
                    width: Some(WIDTH),
                    on_dismiss: Some(std::sync::Arc::new(|ctx, _| {
                        ctx.dispatch_typed_action(ThemeCreatorAction::Cancel)
                    })),
                    dismiss_keystroke: None,
                    footer: Some(Box::new(move |_: &Appearance| footer)),
                },
            },
        )
    }
}

impl TypedActionView for ThemeCreatorDialog {
    type Action = ThemeCreatorAction;

    fn handle_action(&mut self, action: &ThemeCreatorAction, ctx: &mut ViewContext<Self>) {
        match action {
            ThemeCreatorAction::Cancel => self.cancel(ctx),
            ThemeCreatorAction::OpenFilePicker => self.open_file_picker(ctx),
            ThemeCreatorAction::SetBackgroundColor(index) => self.set_background_color(*index, ctx),
            ThemeCreatorAction::Create => self.create_theme(ctx),
            ThemeCreatorAction::ImageSelected(path) => {
                self.set_theme_from_image_path(path.clone(), ctx)
            }
            ThemeCreatorAction::FilePickerCancelled => self.handle_file_picker_cancelled(ctx),
        }
        ctx.notify();
    }
}
