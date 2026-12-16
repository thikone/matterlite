// SPDX-License-Identifier: AGPL-3.0-only

//! What a post shows besides its message (WebApp.md §11.4, M6 step 10): the server's
//! `metadata.embeds` as a link preview (OpenGraph), an image preview or a quoted post
//! (permalink), and integrations' `props.attachments` (Slack-style message attachments).
//! UI-independent; the attachments' Markdown is rendered into [`MessageDoc`]s.

use mm_model::{ChannelId, Post};
use serde_json::{Map, Value};

use crate::{Context, MessageDoc};

/// OpenGraph thumbnails are drawn this big (the webapp's `OPEN_GRAPH_THUMBNAIL_SIZE`).
pub const THUMBNAIL_SIZE: f32 = 80.;
/// A large OpenGraph image fits in this box (`OPEN_GRAPH_MAX_IMAGE_*`).
pub const LARGE_IMAGE_WIDTH: f32 = 392.;
pub const LARGE_IMAGE_HEIGHT: f32 = 240.;
/// An image preview or an attachment's image fits in this box.
pub const IMAGE_WIDTH: f32 = 480.;
pub const IMAGE_HEIGHT: f32 = 360.;
/// An attachment's footer is cut at this many characters (`MAX_ATTACHMENT_FOOTER_LENGTH`).
pub const FOOTER_LENGTH: usize = 300;

/// An image on the web, with its size when the server measured it (`metadata.images`).
#[derive(Clone, Debug, PartialEq)]
pub struct WebImage {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

impl WebImage {
    fn of(url: &str, post: &Post) -> Option<Self> {
        if !is_web_url(url) {
            return None;
        }
        let (width, height) = measured(post, url).unwrap_or((0, 0));
        Some(Self {
            url: url.to_owned(),
            width,
            height,
        })
    }

    /// Its size scaled to fit `max_width` × `max_height` (never enlarged), or `None` when
    /// it isn't known.
    pub fn fit(&self, max_width: f32, max_height: f32) -> Option<(f32, f32)> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let (width, height) = (self.width as f32, self.height as f32);
        let ratio = (max_width / width).min(max_height / height).min(1.);
        Some(((width * ratio).round(), (height * ratio).round()))
    }
}

/// The preview under a message: the server's first embed, as the webapp shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Embed {
    Link(LinkPreview),
    Image(WebImage),
    Permalink(Box<PermalinkPreview>),
}

/// An OpenGraph link preview.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkPreview {
    pub url: String,
    pub site_name: Option<String>,
    /// The page's title, else its address.
    pub title: String,
    pub description: Option<String>,
    pub image: Option<WebImage>,
    /// The image is wide: drawn under the text, up to [`LARGE_IMAGE_WIDTH`]; else a
    /// thumbnail beside it.
    pub large: bool,
}

/// A quoted post (a permalink in the message).
#[derive(Clone, Debug, PartialEq)]
pub struct PermalinkPreview {
    pub url: String,
    pub post: Post,
    pub channel_id: ChannelId,
    /// "Dev", or the other person of a DM as the server names it.
    pub channel_name: String,
    pub team_name: String,
}

/// The preview of a post, if any: its first embed. A link preview the author removed
/// (`remove_link_preview`) or with nothing to show isn't one; message attachments are
/// [`attachments`].
pub fn embed(post: &Post) -> Option<Embed> {
    if post.is_system() || post.is_deleted() {
        return None;
    }
    let first = post.metadata.as_ref()?.embeds.first()?;
    let url = first.get("url").and_then(Value::as_str).unwrap_or_default();
    let data = first.get("data");
    match first.get("type").and_then(Value::as_str)? {
        "opengraph" => {
            if post
                .props
                .get("remove_link_preview")
                .and_then(Value::as_str)
                == Some("true")
            {
                return None;
            }
            link_preview(post, url, data?)
        }
        "image" => WebImage::of(url, post).map(Embed::Image),
        "permalink" => {
            let data = data?;
            let quoted: Post = serde_json::from_value(data.get("post")?.clone()).ok()?;
            if quoted.id.is_empty() {
                return None;
            }
            let text = |key: &str| {
                data.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Some(Embed::Permalink(Box::new(PermalinkPreview {
                url: url.to_owned(),
                channel_id: ChannelId::new(text("channel_id")),
                channel_name: text("channel_display_name"),
                team_name: text("team_name"),
                post: quoted,
            })))
        }
        _ => None,
    }
}

fn link_preview(post: &Post, url: &str, data: &Value) -> Option<Embed> {
    let text = |key: &str| {
        data.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(decode_entities)
    };
    let url = text("url").unwrap_or_else(|| url.to_owned());
    let title = text("title").unwrap_or_else(|| url.clone());
    if title.is_empty() {
        return None;
    }
    let image = best_image(post, data);
    let large = image.as_ref().is_some_and(|image| {
        image.width >= 150
            && image.height > 0
            && image.width as f32 / image.height as f32 >= 4. / 3.
    });
    Some(Embed::Link(LinkPreview {
        url,
        site_name: text("site_name"),
        title,
        description: text("description"),
        image,
        large,
    }))
}

/// The OpenGraph image nearest to the thumbnail's size (the webapp's `getBestImage`):
/// images of unknown size count only when none is known.
fn best_image(post: &Post, data: &Value) -> Option<WebImage> {
    let images = data.get("images")?.as_array()?;
    let mut best: Option<(WebImage, Option<f32>)> = None;
    for image in images {
        let url = ["secure_url", "url"]
            .iter()
            .filter_map(|key| image.get(*key).and_then(Value::as_str))
            .find(|url| !url.is_empty())?;
        let Some(mut found) = WebImage::of(url, post) else {
            continue;
        };
        let given = |key: &str| image.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
        if given("width") > 0 && given("height") > 0 {
            (found.width, found.height) = (given("width"), given("height"));
        }
        let distance = (found.width > 0 && found.height > 0).then(|| {
            ((found.width as f32 - THUMBNAIL_SIZE).powi(2)
                + (found.height as f32 - THUMBNAIL_SIZE).powi(2))
            .sqrt()
        });
        let better = match (&best, distance) {
            (None, _) => true,
            (Some((_, Some(known))), Some(distance)) => distance < *known,
            (Some((_, None)), Some(_)) => true,
            (Some(_), None) => false,
        };
        if better {
            best = Some((found, distance));
        }
    }
    best.map(|(image, _)| image)
}

/// An integration's message attachment (`props.attachments`), its Markdown rendered.
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    /// The bar on its left: `#rrggbb`, or `good`, `warning` and `danger` as colours.
    pub color: Option<(u8, u8, u8)>,
    pub pretext: Option<MessageDoc>,
    pub author_name: Option<String>,
    pub author_link: Option<String>,
    pub author_icon: Option<WebImage>,
    pub title: Option<String>,
    pub title_link: Option<String>,
    pub text: Option<MessageDoc>,
    pub fields: Vec<Field>,
    pub image: Option<WebImage>,
    pub thumb: Option<WebImage>,
    pub footer: Option<String>,
    pub footer_icon: Option<WebImage>,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub title: String,
    pub value: MessageDoc,
    /// Half width: two short fields share a row.
    pub short: bool,
}

/// A button or menu of an interactive message.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: String,
    pub name: String,
    /// `good`, `primary`, `danger`, … or `#rrggbb` (buttons).
    pub style: Option<String>,
    pub disabled: bool,
    /// Sent back with the action, as the server gave it.
    pub cookie: String,
    pub kind: ActionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionKind {
    Button,
    /// A menu: its options (text, value), or the users or channels of the server
    /// (`data_source`), which MatterLite offers in a picker with a filter.
    Select {
        options: Vec<(String, String)>,
        data_source: Option<String>,
    },
}

/// The post's message attachments, in order (none for a system message).
pub fn attachments(post: &Post, context: &Context) -> Vec<Attachment> {
    if post.is_system() || post.is_deleted() {
        return Vec::new();
    }
    let Some(list) = post.props.get("attachments").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(Value::as_object)
        .map(|attachment| parse_attachment(post, attachment, context))
        .collect()
}

fn parse_attachment(post: &Post, attachment: &Map<String, Value>, context: &Context) -> Attachment {
    let text = |key: &str| {
        attachment
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let markdown = |key: &str| text(key).map(|text| crate::render(text, context));
    let image = |key: &str| text(key).and_then(|url| WebImage::of(url, post));
    let link = |key: &str| text(key).filter(|url| is_web_url(url)).map(str::to_owned);
    let fields = attachment
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|field| {
            let title = field
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // Values may be numbers.
            let value = match field.get("value") {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Null) | None => String::new(),
                Some(other) => other.to_string(),
            };
            (!title.is_empty() || !value.is_empty()).then(|| Field {
                title: decode_entities(title),
                value: crate::render(&value, context),
                short: field.get("short").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    let actions = attachment
        .get("actions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_action)
        .collect();
    let footer = text("footer").map(|footer| {
        let mut footer: String = footer.chars().take(FOOTER_LENGTH).collect();
        if text("footer").is_some_and(|whole| whole.chars().count() > FOOTER_LENGTH) {
            footer.push('…');
        }
        footer
    });
    Attachment {
        color: text("color").and_then(parse_color),
        pretext: markdown("pretext"),
        author_name: text("author_name").map(decode_entities),
        author_link: link("author_link"),
        author_icon: image("author_icon"),
        title: text("title").map(decode_entities),
        title_link: link("title_link"),
        text: markdown("text"),
        fields,
        image: image("image_url"),
        thumb: image("thumb_url"),
        footer,
        footer_icon: image("footer_icon"),
        actions,
    }
}

fn parse_action(action: &Value) -> Option<Action> {
    let text = |key: &str| {
        action
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (id, name) = (text("id"), text("name"));
    if id.is_empty() || name.is_empty() {
        return None;
    }
    let kind = if text("type") == "select" {
        let options = action
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|option| {
                let text = option.get("text")?.as_str()?.to_owned();
                let value = option.get("value")?.as_str()?.to_owned();
                Some((text, value))
            })
            .collect();
        ActionKind::Select {
            options,
            data_source: Some(text("data_source")).filter(|source| !source.is_empty()),
        }
    } else {
        ActionKind::Button
    };
    Some(Action {
        id,
        name: decode_entities(&name),
        style: Some(text("style")).filter(|style| !style.is_empty()),
        disabled: action
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        cookie: text("cookie"),
        kind,
    })
}

/// `#rgb`, `#rrggbb`, or the webapp's named attachment colours.
pub fn parse_color(color: &str) -> Option<(u8, u8, u8)> {
    match color {
        "good" => return Some((0x00, 0xc1, 0x00)),
        "warning" => return Some((0xde, 0xde, 0x01)),
        "danger" => return Some((0xe4, 0x03, 0x03)),
        _ => {}
    }
    let hex = color.strip_prefix('#')?;
    let digit = |i: usize, len: usize| u8::from_str_radix(hex.get(i..i + len)?, 16).ok();
    match hex.len() {
        6 => Some((digit(0, 2)?, digit(2, 2)?, digit(4, 2)?)),
        3 => Some((digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17)),
        _ => None,
    }
}

/// The size the server measured for an image of the post (`metadata.images`).
fn measured(post: &Post, url: &str) -> Option<(u32, u32)> {
    let image = post.metadata.as_ref()?.images.get(url)?;
    let size = |key: &str| image.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
    Some((size("width"), size("height")))
}

fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// The HTML entities integrations and sites leave in titles (the webapp's
/// `decodeHtmlEntities`).
fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&")
}

#[cfg(test)]
#[path = "embeds_tests.rs"]
mod tests;
