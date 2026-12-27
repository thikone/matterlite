// SPDX-License-Identifier: AGPL-3.0-only

//! What a message shows under its text besides files (M6 step 10, WebApp.md §11.4): a link
//! preview (OpenGraph), an image preview, a quoted post (permalink) and integrations'
//! message attachments with their buttons and menus. The model is
//! [`mm_render::embeds`]; this draws it. Web images come from the account's folder once
//! fetched (`mm_sync::ImageKey::Web`); until then a placeholder of their size holds the
//! place.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use mm_model::{ChannelId, Post, PostId};
use mm_render::embeds::{
    self, Action, ActionKind, Attachment, Embed, LinkPreview, PermalinkPreview, WebImage,
};
use mm_render::{Block, MessageDoc, Span, Style};
use warp_core::ui::icons::Icon;
use warpui::assets::asset_cache::AssetSource;
use warpui::color::ColorU;
use warpui::elements::{
    Border, CacheOption, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Empty,
    Expanded, Flex, Hoverable, Image, MainAxisSize, MouseStateHandle, ParentElement, Radius,
    Shrinkable, Text, Wrap,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{Element, EventContext};

use ml_workspace::tooltips::{button_tooltip, tooltip_button};
use warp_core::ui::appearance::Appearance;
use warpui::ui_components::button::ButtonTooltipPosition;

use crate::chats_view::{fade, icon};
use crate::message::{CustomEmoji, MessageRenderer, OnClick, Palette, Target};

/// Cards are at most this wide.
const MAX_WIDTH: f32 = 560.;
/// An attachment's thumbnail (the webapp's `attachment__thumb-container`).
const THUMB_SIZE: f32 = 75.;
/// An image whose size the server didn't measure.
const UNKNOWN_SIZE: (f32, f32) = (240., 160.);
/// The quoted post's text is cut after this many blocks.
const QUOTE_BLOCKS: usize = 6;

/// A post's previews, parsed (kept while the post isn't edited).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Extras {
    pub embed: Option<Embed>,
    pub attachments: Vec<Attachment>,
    /// The quoted post's message, rendered.
    pub quoted: Option<MessageDoc>,
}

/// Whether a post may have previews (most posts don't: no parsing for them).
pub(crate) fn may_have_extras(post: &Post) -> bool {
    post.props.contains_key("attachments")
        || post
            .metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.embeds.is_empty())
}

pub(crate) fn parse(post: &Post, context: &mm_render::Context) -> Extras {
    let embed = embeds::embed(post);
    let quoted = match &embed {
        Some(Embed::Permalink(preview)) => {
            let mut doc = mm_render::render_post(&preview.post, context);
            if doc.blocks.len() > QUOTE_BLOCKS {
                doc.blocks.truncate(QUOTE_BLOCKS);
                doc.blocks
                    .push(Block::Paragraph(vec![Span::text("…", Style::default())]));
            }
            Some(doc)
        }
        _ => None,
    };
    Extras {
        embed,
        attachments: embeds::attachments(post, context),
        quoted,
    }
}

/// The web images a post's previews show, to fetch them (without rendering Markdown).
pub(crate) fn image_urls(post: &Post, link_previews: bool) -> Vec<String> {
    let mut urls = Vec::new();
    match embeds::embed(post) {
        Some(Embed::Link(link)) if link_previews => urls.extend(link.image.map(|image| image.url)),
        Some(Embed::Image(image)) => urls.push(image.url),
        _ => {}
    }
    if !post.is_system()
        && let Some(list) = post
            .props
            .get("attachments")
            .and_then(serde_json::Value::as_array)
    {
        for attachment in list {
            for key in ["author_icon", "image_url", "thumb_url", "footer_icon"] {
                if let Some(url) = attachment.get(key).and_then(serde_json::Value::as_str) {
                    let url = url.trim();
                    let lower = url.to_ascii_lowercase();
                    if lower.starts_with("https://") || lower.starts_with("http://") {
                        urls.push(url.to_owned());
                    }
                }
            }
        }
    }
    urls
}

/// What a click on a preview's button does, through the view showing it.
pub(crate) type OnAction = Rc<dyn Fn(EmbedAction, &mut EventContext)>;

/// What the buttons and links of the previews do.
#[derive(Clone, Debug, PartialEq)]
pub enum EmbedAction {
    /// Shows or hides a post's image preview (an image link, or a large link preview's
    /// image).
    ToggleImage(PostId),
    /// "Remove link preview" on my post.
    RemovePreview(PostId),
    /// "Jump" on a quoted post.
    GoToPost { channel: ChannelId, post: PostId },
    /// A button, or a menu's option.
    Run {
        post: PostId,
        action: String,
        cookie: String,
        selected: String,
    },
    /// Opens or closes a menu's options.
    ToggleMenu { post: PostId, action: String },
    /// A menu of users or channels (`data_source`): a picker with a filter, then `Run` with
    /// the choice.
    Pick {
        post: PostId,
        action: String,
        cookie: String,
        name: String,
        data_source: String,
    },
}

/// A button's or menu's state after a click.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionState {
    Running,
    Failed(String),
}

/// What drawing a post's previews needs besides them.
pub(crate) struct EmbedView<'a> {
    pub post: &'a Post,
    pub appearance: &'a Appearance,
    pub palette: &'a Palette,
    pub custom_emoji: &'a CustomEmoji,
    pub on_click: OnClick,
    pub on_action: OnAction,
    /// Hover states, by element.
    pub state: &'a dyn Fn(&str) -> MouseStateHandle,
    /// The web images on disk, by address.
    pub images: &'a HashMap<String, PathBuf>,
    pub link_previews: bool,
    pub image_open: bool,
    /// My post: its link preview can be removed.
    pub mine: bool,
    /// The quoted post's author and time.
    pub quoted_by: Option<(String, String)>,
    /// This post's buttons and menus after a click, by action.
    pub actions: Option<&'a HashMap<String, ActionState>>,
    /// The menu whose options are open.
    pub menu: Option<&'a str>,
}

impl EmbedView<'_> {
    pub fn render(&self, extras: &Extras) -> Option<Box<dyn Element>> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(6.);
        let mut any = false;
        match &extras.embed {
            Some(Embed::Link(link)) if self.link_previews => {
                column.add_child(self.link_preview(link));
                any = true;
            }
            Some(Embed::Image(image)) => {
                column.add_child(self.image_preview(image));
                any = true;
            }
            Some(Embed::Permalink(preview)) => {
                if let Some(doc) = &extras.quoted {
                    column.add_child(self.quoted(preview, doc));
                    any = true;
                }
            }
            _ => {}
        }
        for (k, attachment) in extras.attachments.iter().enumerate() {
            column.add_child(self.attachment(k, attachment));
            any = true;
        }
        any.then(|| column.finish())
    }

    fn small(&self) -> f32 {
        self.palette.size - 2.
    }

    fn doc(&self, doc: &MessageDoc) -> Box<dyn Element> {
        MessageRenderer {
            leaves: None,
            palette: self.palette,
            custom_emoji: self.custom_emoji,
            on_click: self.on_click.clone(),
            muted: false,
        }
        .render(doc)
    }

    /// Plain text that wraps, as a message paragraph.
    fn paragraph(&self, text: &str, style: Style) -> Box<dyn Element> {
        self.doc(&MessageDoc {
            blocks: vec![Block::Paragraph(vec![Span::text(text, style)])],
            jumbo_emoji: false,
        })
    }

    fn web_image(&self, image: &WebImage, size: (f32, f32)) -> Box<dyn Element> {
        let picture = match self.images.get(&image.url) {
            Some(path) => Image::new(
                AssetSource::LocalFile {
                    path: path.to_string_lossy().into_owned(),
                    content_version: None,
                },
                CacheOption::BySize,
            )
            .finish(),
            None => Container::new(Empty::new().finish())
                .with_background_color(fade(self.palette.text, 0.06))
                .finish(),
        };
        Container::new(
            ConstrainedBox::new(picture)
                .with_width(size.0)
                .with_height(size.1)
                .finish(),
        )
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish()
    }

    /// A link-coloured text that opens `url`.
    fn link(
        &self,
        key: &str,
        label: String,
        url: String,
        size: f32,
        bold: bool,
    ) -> Box<dyn Element> {
        let on_click = self.on_click.clone();
        let (font, link) = (self.palette.font, self.palette.link);
        Hoverable::new((self.state)(key), move |mouse| {
            let mut properties = Properties::default();
            if bold {
                properties = properties.weight(Weight::Semibold);
            }
            let color = if mouse.is_hovered() {
                fade(link, 0.8)
            } else {
                link
            };
            Text::new_inline(label.clone(), font, size)
                .with_color(color)
                .with_style(properties)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| on_click(Target::Url(url.clone()), ctx))
        .finish()
    }

    /// A small text button.
    fn text_button(&self, key: &str, label: &str, action: EmbedAction) -> Box<dyn Element> {
        let on_action = self.on_action.clone();
        let (font, size, muted, text) = (
            self.palette.font,
            self.small(),
            self.palette.muted,
            self.palette.text,
        );
        let label = label.to_owned();
        Hoverable::new((self.state)(key), move |mouse| {
            Text::new_inline(label.clone(), font, size)
                .with_color(if mouse.is_hovered() { text } else { muted })
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| on_action(action.clone(), ctx))
        .finish()
    }

    /// A bordered box; `bar`: a coloured bar on its left (a message attachment's colour).
    fn card(&self, child: Box<dyn Element>, bar: Option<ColorU>) -> Box<dyn Element> {
        let inner = Container::new(child).with_uniform_padding(10.).finish();
        let content = match bar {
            Some(bar) => Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    ConstrainedBox::new(
                        Container::new(Empty::new().finish())
                            .with_background_color(bar)
                            .finish(),
                    )
                    .with_width(4.)
                    .finish(),
                )
                .with_child(Shrinkable::new(1., inner).finish())
                .finish(),
            None => inner,
        };
        ConstrainedBox::new(
            Container::new(content)
                .with_border(Border::all(1.).with_border_color(self.palette.border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                .finish(),
        )
        .with_max_width(MAX_WIDTH)
        .finish()
    }

    fn link_preview(&self, link: &LinkPreview) -> Box<dyn Element> {
        let small = self.small();
        let mut text = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.);
        let mut top = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        top.add_child(
            Expanded::new(
                1.,
                Text::new_inline(
                    link.site_name.clone().unwrap_or_default(),
                    self.palette.font,
                    small,
                )
                .with_color(self.palette.muted)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
            )
            .finish(),
        );
        if self.mine {
            let on_action = self.on_action.clone();
            let post = self.post.id.clone();
            let (muted, text_color) = (self.palette.muted, self.palette.text);
            let tip = button_tooltip(self.appearance, "Remove the link preview", None);
            top.add_child(
                tooltip_button(
                    (self.state)("remove"),
                    tip,
                    ButtonTooltipPosition::Above,
                    move |over| icon(Icon::X, if over { text_color } else { muted }, small),
                )
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| on_action(EmbedAction::RemovePreview(post.clone()), ctx))
                .finish(),
            );
        }
        text.add_child(top.finish());
        text.add_child(self.link(
            "title",
            link.title.clone(),
            link.url.clone(),
            self.palette.size,
            true,
        ));
        if let Some(description) = &link.description {
            let description: String = description.chars().take(300).collect();
            text.add_child(self.paragraph(&description, Style::default()));
        }
        let body: Box<dyn Element> = match &link.image {
            Some(image) if !link.large => {
                let size = image
                    .fit(embeds::THUMBNAIL_SIZE, embeds::THUMBNAIL_SIZE)
                    .unwrap_or((embeds::THUMBNAIL_SIZE, embeds::THUMBNAIL_SIZE));
                Flex::row()
                    .with_spacing(10.)
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_child(Shrinkable::new(1., text.finish()).finish())
                    .with_child(self.web_image(image, size))
                    .finish()
            }
            Some(image) => {
                let size = image
                    .fit(embeds::LARGE_IMAGE_WIDTH, embeds::LARGE_IMAGE_HEIGHT)
                    .unwrap_or(UNKNOWN_SIZE);
                text.add_child(self.image_toggle());
                if self.image_open {
                    text.add_child(self.clickable_image("image", image, size, &link.url));
                }
                text.finish()
            }
            None => text.finish(),
        };
        self.card(body, None)
    }

    /// "▾ Hide image preview" / "▸ Show image preview".
    fn image_toggle(&self) -> Box<dyn Element> {
        let label = if self.image_open {
            "▾ Hide image preview"
        } else {
            "▸ Show image preview"
        };
        self.text_button(
            "toggle",
            label,
            EmbedAction::ToggleImage(self.post.id.clone()),
        )
    }

    fn clickable_image(
        &self,
        key: &str,
        image: &WebImage,
        size: (f32, f32),
        url: &str,
    ) -> Box<dyn Element> {
        let picture = self.web_image(image, size);
        let on_click = self.on_click.clone();
        let url = url.to_owned();
        Hoverable::new((self.state)(key), move |_| picture)
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| on_click(Target::Url(url.clone()), ctx))
            .finish()
    }

    fn image_preview(&self, image: &WebImage) -> Box<dyn Element> {
        let size = image
            .fit(embeds::IMAGE_WIDTH, embeds::IMAGE_HEIGHT)
            .unwrap_or(UNKNOWN_SIZE);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(4.)
            .with_child(self.image_toggle());
        if self.image_open {
            column.add_child(self.clickable_image("image", image, size, &image.url));
        }
        column.finish()
    }

    fn quoted(&self, preview: &PermalinkPreview, doc: &MessageDoc) -> Box<dyn Element> {
        let small = self.small();
        let (author, when) = self.quoted_by.clone().unwrap_or_default();
        let mut header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.)
            .with_child(
                Text::new_inline(author, self.palette.font, self.palette.size)
                    .with_color(self.palette.text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .with_child(
                Text::new_inline(when, self.palette.font, small)
                    .with_color(self.palette.muted)
                    .finish(),
            );
        header.add_child(Expanded::new(1., Empty::new().finish()).finish());
        header.add_child(self.text_button(
            "jump",
            "Jump",
            EmbedAction::GoToPost {
                channel: preview.channel_id.clone(),
                post: preview.post.id.clone(),
            },
        ));
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.)
            .with_child(header.finish())
            .with_child(self.doc(doc));
        if !preview.channel_name.is_empty() {
            column.add_child(
                Text::new_inline(
                    format!("Originally posted in ~{}", preview.channel_name),
                    self.palette.font,
                    small,
                )
                .with_color(self.palette.muted)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
            );
        }
        self.card(column.finish(), None)
    }

    fn attachment(&self, k: usize, attachment: &Attachment) -> Box<dyn Element> {
        let small = self.small();
        let mut outer = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);
        if let Some(pretext) = &attachment.pretext {
            outer.add_child(self.doc(pretext));
        }
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);
        if attachment.author_name.is_some() || attachment.author_icon.is_some() {
            let mut author = Flex::row()
                .with_spacing(6.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center);
            if let Some(icon) = &attachment.author_icon {
                author.add_child(self.web_image(icon, (14., 14.)));
            }
            let name = attachment.author_name.clone().unwrap_or_default();
            author.add_child(match &attachment.author_link {
                Some(link) => self.link(&format!("author{k}"), name, link.clone(), small, false),
                None => Text::new_inline(name, self.palette.font, small)
                    .with_color(self.palette.muted)
                    .finish(),
            });
            body.add_child(author.finish());
        }
        if let Some(title) = &attachment.title {
            body.add_child(match &attachment.title_link {
                Some(link) => self.link(
                    &format!("title{k}"),
                    title.clone(),
                    link.clone(),
                    self.palette.size,
                    true,
                ),
                None => Text::new_inline(title.clone(), self.palette.font, self.palette.size)
                    .with_color(self.palette.text)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            });
        }
        if let Some(text) = &attachment.text {
            body.add_child(self.doc(text));
        }
        if !attachment.fields.is_empty() {
            body.add_child(self.fields(attachment));
        }
        if let Some(image) = &attachment.image {
            let size = image
                .fit(embeds::IMAGE_WIDTH - 40., embeds::IMAGE_HEIGHT)
                .unwrap_or(UNKNOWN_SIZE);
            body.add_child(self.clickable_image(&format!("image{k}"), image, size, &image.url));
        }
        if attachment.footer.is_some() || attachment.footer_icon.is_some() {
            let mut footer = Flex::row()
                .with_spacing(6.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center);
            if let Some(icon) = &attachment.footer_icon {
                footer.add_child(self.web_image(icon, (16., 16.)));
            }
            footer.add_child(
                Shrinkable::new(
                    1.,
                    Text::new_inline(
                        attachment.footer.clone().unwrap_or_default(),
                        self.palette.font,
                        small,
                    )
                    .with_color(self.palette.muted)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
                )
                .finish(),
            );
            body.add_child(footer.finish());
        }
        if !attachment.actions.is_empty() {
            body.add_child(self.actions(&attachment.actions));
        }
        let content: Box<dyn Element> = match &attachment.thumb {
            Some(thumb) => {
                let size = thumb
                    .fit(THUMB_SIZE, THUMB_SIZE)
                    .unwrap_or((THUMB_SIZE, THUMB_SIZE));
                Flex::row()
                    .with_spacing(10.)
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_child(Shrinkable::new(1., body.finish()).finish())
                    .with_child(self.web_image(thumb, size))
                    .finish()
            }
            None => body.finish(),
        };
        let bar = attachment
            .color
            .map(|(r, g, b)| ColorU::new(r, g, b, 255))
            .unwrap_or(self.palette.border);
        outer.add_child(self.card(content, Some(bar)));
        outer.finish()
    }

    /// Short fields two to a row, long ones on their own (the webapp's fields table).
    fn fields(&self, attachment: &Attachment) -> Box<dyn Element> {
        let small = self.small();
        let half = (MAX_WIDTH - 40.) / 2.;
        let mut wrap = Wrap::row().with_spacing(12.).with_run_spacing(6.);
        for field in &attachment.fields {
            let width = if field.short {
                half - 6.
            } else {
                MAX_WIDTH - 40.
            };
            let column = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(2.)
                .with_child(
                    Text::new_inline(field.title.clone(), self.palette.font, small)
                        .with_color(self.palette.text)
                        .with_style(Properties::default().weight(Weight::Semibold))
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .with_child(self.doc(&field.value))
                .finish();
            wrap.add_child(ConstrainedBox::new(column).with_width(width).finish());
        }
        wrap.finish()
    }

    fn actions(&self, actions: &[Action]) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(4.);
        let mut row = Wrap::row().with_spacing(6.).with_run_spacing(6.);
        let mut errors = Vec::new();
        let mut open_menu = None;
        for action in actions {
            let state = self.actions.and_then(|states| states.get(&action.id));
            if let Some(ActionState::Failed(error)) = state {
                errors.push(format!("{}: {error}", action.name));
            }
            let running = state == Some(&ActionState::Running);
            let (label, enabled, on_click) = match &action.kind {
                ActionKind::Button => (
                    action.name.clone(),
                    !action.disabled && !running,
                    EmbedAction::Run {
                        post: self.post.id.clone(),
                        action: action.id.clone(),
                        cookie: action.cookie.clone(),
                        selected: String::new(),
                    },
                ),
                ActionKind::Select {
                    options,
                    data_source,
                } => {
                    let open = self.menu == Some(action.id.as_str());
                    if open {
                        open_menu = Some(action);
                    }
                    match data_source {
                        // Users or channels: a picker with a filter (too many for a list).
                        Some(source) if source == "users" || source == "channels" => (
                            format!("{} ▾", action.name),
                            !action.disabled && !running,
                            EmbedAction::Pick {
                                post: self.post.id.clone(),
                                action: action.id.clone(),
                                cookie: action.cookie.clone(),
                                name: action.name.clone(),
                                data_source: source.clone(),
                            },
                        ),
                        _ => (
                            format!("{} {}", action.name, if open { "▴" } else { "▾" }),
                            !action.disabled
                                && !running
                                && data_source.is_none()
                                && !options.is_empty(),
                            EmbedAction::ToggleMenu {
                                post: self.post.id.clone(),
                                action: action.id.clone(),
                            },
                        ),
                    }
                }
            };
            let label = if running {
                format!("{label} …")
            } else {
                label
            };
            row.add_child(self.button(
                &format!("action:{}", action.id),
                label,
                action.style.as_deref(),
                enabled,
                on_click,
            ));
        }
        column.add_child(row.finish());
        if let Some(action) = open_menu
            && let ActionKind::Select { options, .. } = &action.kind
        {
            let mut menu = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(0.);
            for (text, value) in options {
                let on_action = self.on_action.clone();
                let run = EmbedAction::Run {
                    post: self.post.id.clone(),
                    action: action.id.clone(),
                    cookie: action.cookie.clone(),
                    selected: value.clone(),
                };
                let (font, size, color) =
                    (self.palette.font, self.palette.size - 1., self.palette.text);
                let label = text.clone();
                menu.add_child(
                    Hoverable::new(
                        (self.state)(&format!("option:{}:{value}", action.id)),
                        move |mouse| {
                            let mut container = Container::new(
                                Text::new_inline(label.clone(), font, size)
                                    .with_color(color)
                                    .finish(),
                            )
                            .with_horizontal_padding(10.)
                            .with_vertical_padding(4.);
                            if mouse.is_hovered() {
                                container = container.with_background_color(fade(color, 0.08));
                            }
                            container.finish()
                        },
                    )
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| on_action(run.clone(), ctx))
                    .finish(),
                );
            }
            column.add_child(
                ConstrainedBox::new(
                    Container::new(menu.finish())
                        .with_border(Border::all(1.).with_border_color(self.palette.border))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                        .finish(),
                )
                .with_max_width(280.)
                .finish(),
            );
        }
        for error in errors {
            column.add_child(
                Text::new_inline(error, self.palette.font, self.small())
                    .with_color(ColorU::new(0xd2, 0x4b, 0x4e, 255))
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        column.finish()
    }

    fn button(
        &self,
        key: &str,
        label: String,
        style: Option<&str>,
        enabled: bool,
        action: EmbedAction,
    ) -> Box<dyn Element> {
        let accent = match style {
            Some("good" | "success") => ColorU::new(0x3d, 0xb8, 0x87, 255),
            Some("danger") => ColorU::new(0xd2, 0x4b, 0x4e, 255),
            Some("warning") => ColorU::new(0xff, 0xbc, 0x1f, 255),
            Some("primary") => self.palette.link,
            Some(other) => embeds::parse_color(other)
                .map_or(self.palette.link, |(r, g, b)| ColorU::new(r, g, b, 255)),
            None => self.palette.link,
        };
        let (font, size) = (self.palette.font, self.palette.size - 1.);
        let muted = self.palette.muted;
        let on_action = self.on_action.clone();
        let hoverable = Hoverable::new((self.state)(key), move |mouse| {
            let color = if enabled { accent } else { muted };
            let background = if enabled && mouse.is_hovered() {
                fade(accent, 0.16)
            } else {
                fade(color, 0.08)
            };
            Container::new(
                Text::new_inline(label.clone(), font, size)
                    .with_color(color)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .with_horizontal_padding(10.)
            .with_vertical_padding(4.)
            .with_background_color(background)
            .with_border(Border::all(1.).with_border_color(fade(color, 0.4)))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish()
        });
        if !enabled {
            return hoverable.finish();
        }
        hoverable
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| on_action(action.clone(), ctx))
            .finish()
    }
}

#[cfg(test)]
#[path = "embed_cards_tests.rs"]
mod tests;
