// SPDX-License-Identifier: AGPL-3.0-only

//! File cards in the timeline (MatterLite.md §14.2, M6 step 3): a post's attachments under
//! its message. An image shows its preview (else its thumbnail, else the blurred
//! `mini_preview` that comes with the post) at its aspect ratio, with its name and size
//! under it. Any other file is a card with an icon by type, its name and its size. A click
//! opens the file, downloading it first if it isn't on disk; the card shows the progress
//! (with a cancel button) or why it failed.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use mm_model::{FileId, FileInfo};
use warp_core::ui::icons::Icon;
use warpui::assets::asset_cache::AssetSource;
use warpui::color::ColorU;
use warpui::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Flex,
    Hoverable, Image, MainAxisSize, MouseStateHandle, ParentElement as _, Radius, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::image_cache::CacheOption;
use warpui::platform::Cursor;

use ml_workspace::tooltips::tooltip_button;
use warpui::ui_components::button::ButtonTooltipPosition;

use crate::chats_view::{fade, icon};

/// The largest image shown in the timeline.
pub(crate) const IMAGE_MAX_WIDTH: f32 = 360.;
pub(crate) const IMAGE_MAX_HEIGHT: f32 = 240.;
/// The width of a card (as the webapp's file attachments).
const CARD_WIDTH: f32 = 280.;

/// What a file is, for its icon (and later its viewer).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FileKind {
    Image,
    /// Code, text, logs, data and Markdown.
    Text,
    /// PDF, office documents.
    Document,
    Archive,
    /// Audio and video.
    Media,
    Other,
}

const TEXT: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "yaml", "yml", "toml", "xml", "ini",
    "conf", "cfg", "rs", "go", "py", "js", "ts", "tsx", "jsx", "java", "kt", "c", "h", "cpp",
    "hpp", "cs", "rb", "php", "swift", "sh", "bash", "ps1", "bat", "sql", "html", "htm", "css",
    "scss", "svg", "ipynb", "diff", "patch", "env", "lua", "r", "scala", "dart", "proto",
];
const DOCUMENT: &[&str] = &[
    "pdf", "doc", "docx", "odt", "rtf", "xls", "xlsx", "ods", "ppt", "pptx", "odp", "pages",
    "numbers", "key", "epub",
];
const ARCHIVE: &[&str] = &[
    "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "jar", "war",
];
const MEDIA: &[&str] = &[
    "mp3", "wav", "ogg", "flac", "m4a", "aac", "mp4", "mov", "avi", "mkv", "webm", "m4v",
];
/// Opened by the system only after the user confirms (§14.3).
const EXECUTABLE: &[&str] = &[
    "exe", "msi", "bat", "cmd", "com", "scr", "ps1", "psm1", "vbs", "js", "jse", "wsf", "hta",
    "lnk", "reg", "cpl", "sh", "bash", "zsh", "command", "app", "pkg", "dmg", "run", "bin",
    "appimage", "deb", "rpm", "jar", "py", "pl", "rb",
];

fn extension(info: &FileInfo) -> String {
    let from_name = info
        .name
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    if info.extension.is_empty() {
        from_name.to_ascii_lowercase()
    } else {
        info.extension.trim_start_matches('.').to_ascii_lowercase()
    }
}

pub(crate) fn kind_of(info: &FileInfo) -> FileKind {
    let extension = extension(info);
    if info.is_image() && extension != "svg" {
        return FileKind::Image;
    }
    let is = |list: &[&str]| list.contains(&extension.as_str());
    if is(TEXT) || info.mime_type.starts_with("text/") {
        FileKind::Text
    } else if is(DOCUMENT) {
        FileKind::Document
    } else if is(ARCHIVE) {
        FileKind::Archive
    } else if is(MEDIA)
        || info.mime_type.starts_with("audio/")
        || info.mime_type.starts_with("video/")
    {
        FileKind::Media
    } else {
        FileKind::Other
    }
}

/// A file the system would run rather than show (§14.3).
pub(crate) fn is_executable(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| EXECUTABLE.contains(&extension.to_ascii_lowercase().as_str()))
}

pub(crate) fn kind_icon(kind: FileKind) -> Icon {
    match kind {
        FileKind::Text => Icon::TextBlock,
        FileKind::Archive => Icon::Archive,
        FileKind::Image | FileKind::Document | FileKind::Media | FileKind::Other => Icon::File,
    }
}

/// "812 B", "2.1 KB", "34 MB", "1.2 GB" (binary units, as the webapp's `fileSizeToString`).
pub(crate) fn human_size(bytes: i64) -> String {
    let bytes = bytes.max(0) as f64;
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024. {
        return format!("{bytes} B");
    }
    let mut value = bytes / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if value < 10. {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// A download the user started, as the card shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Transfer {
    Downloading { done: u64, total: Option<u64> },
    Failed(String),
}

/// What an image card draws.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CardImage {
    /// The preview or thumbnail on disk.
    File(PathBuf),
    /// The `mini_preview`, as a raw asset ([`mini_asset_id`]).
    Mini(String),
    None,
}

#[derive(Clone, Debug)]
pub(crate) struct FileCard {
    pub info: FileInfo,
    pub kind: FileKind,
    pub image: CardImage,
    pub transfer: Option<Transfer>,
}

impl PartialEq for FileCard {
    fn eq(&self, other: &Self) -> bool {
        self.info.id == other.info.id
            && self.info.name == other.info.name
            && self.image == other.image
            && self.transfer == other.transfer
    }
}

impl Hash for FileCard {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.info.id.hash(state);
        self.info.name.hash(state);
        self.info.size.hash(state);
        self.image.hash(state);
        match &self.transfer {
            None => 0u8.hash(state),
            Some(Transfer::Downloading { done, total }) => {
                1u8.hash(state);
                // Redraw in steps of a percent, not every chunk.
                total
                    .map(|total| done * 100 / total.max(1))
                    .unwrap_or(*done >> 16)
                    .hash(state);
            }
            Some(Transfer::Failed(error)) => {
                2u8.hash(state);
                error.hash(state);
            }
        }
    }
}

/// What a chat view knows about the files of its cards.
#[derive(Default)]
pub(crate) struct CardFiles {
    /// The preview (else the thumbnail) on disk, by file.
    pub images: HashMap<FileId, PathBuf>,
    /// Files whose `mini_preview` is in the asset cache.
    pub minis: HashSet<FileId>,
    /// Files whose images were looked for this session.
    pub requested: HashSet<FileId>,
    /// Files the user is opening, and how their downloads go.
    pub opening: HashMap<FileId, FileInfo>,
    pub transfers: HashMap<FileId, Transfer>,
}

impl CardFiles {
    pub fn card(&self, info: &FileInfo) -> FileCard {
        let kind = kind_of(info);
        let image = if kind != FileKind::Image {
            CardImage::None
        } else if let Some(path) = self.images.get(&info.id) {
            CardImage::File(path.clone())
        } else if self.minis.contains(&info.id) {
            CardImage::Mini(mini_asset_id(&info.id))
        } else {
            CardImage::None
        };
        FileCard {
            info: info.clone(),
            kind,
            image,
            transfer: self.transfers.get(&info.id).cloned(),
        }
    }

    /// The image to show for a file, if one is on disk: the preview, else the thumbnail.
    pub fn image_on_disk(account_dir: &Path, id: &FileId) -> Option<PathBuf> {
        [
            mm_sync::files::preview_path(account_dir, id),
            mm_sync::files::thumbnail_path(account_dir, id),
        ]
        .into_iter()
        .find(|path| path.is_file())
    }
}

/// The raw asset id of a file's `mini_preview`.
pub(crate) fn mini_asset_id(id: &FileId) -> String {
    format!("mini-preview:{id}")
}

/// The `mini_preview`'s JPEG bytes.
pub(crate) fn decode_mini(mini_preview: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(mini_preview.trim())
        .ok()
        .filter(|bytes| !bytes.is_empty())
}

/// The size an image is drawn at: its own, fitted into the maximum (a square when unknown).
pub(crate) fn image_size(info: &FileInfo) -> (f32, f32) {
    let (width, height) = if info.width > 0 && info.height > 0 {
        (info.width as f32, info.height as f32)
    } else {
        (160., 160.)
    };
    let scale = (IMAGE_MAX_WIDTH / width)
        .min(IMAGE_MAX_HEIGHT / height)
        .min(1.);
    (
        (width * scale).max(24.).round(),
        (height * scale).max(24.).round(),
    )
}

/// Colours and font of the cards.
#[derive(Clone, Copy)]
pub(crate) struct CardStyle {
    pub font: FamilyId,
    pub size: f32,
    pub text: ColorU,
    pub muted: ColorU,
    pub border: ColorU,
    pub link: ColorU,
    pub error: ColorU,
}

/// "34 MB", "34 MB · Downloading 45%", or the error.
fn detail(card: &FileCard) -> (String, bool) {
    let size = human_size(card.info.size);
    match &card.transfer {
        None => (size, false),
        Some(Transfer::Downloading {
            done,
            total: Some(total),
        }) if *total > 0 => (
            format!("{size} · Downloading {}%", (done * 100 / total).min(100)),
            false,
        ),
        Some(Transfer::Downloading { done, .. }) => (
            format!("{size} · Downloading {}", human_size(*done as i64)),
            false,
        ),
        Some(Transfer::Failed(error)) => (format!("Can't open: {error}"), true),
    }
}

/// A card; `on_open` and `on_cancel` are dispatched on click. `cancel_tooltip`: the cancel
/// button's, while downloading.
pub(crate) fn render_card(
    card: &FileCard,
    style: CardStyle,
    state: MouseStateHandle,
    cancel_state: MouseStateHandle,
    cancel_tooltip: Box<dyn Element>,
    on_open: impl Fn(&mut warpui::EventContext) + 'static,
    on_cancel: impl Fn(&mut warpui::EventContext) + 'static,
) -> Box<dyn Element> {
    let small = style.size - 2.;
    let (detail, failed) = detail(card);
    let downloading = matches!(card.transfer, Some(Transfer::Downloading { .. }));
    if card.kind == FileKind::Image && !failed {
        let (width, height) = image_size(&card.info);
        let caption = format!("{} · {detail}", card.info.name);
        let image = card.image.clone();
        let hoverable = Hoverable::new(state, move |mouse| {
            let picture: Box<dyn Element> = match &image {
                CardImage::File(path) => Image::new(
                    AssetSource::LocalFile {
                        path: path.to_string_lossy().into_owned(),
                        content_version: None,
                    },
                    CacheOption::BySize,
                )
                .finish(),
                CardImage::Mini(id) => {
                    Image::new(AssetSource::Raw { id: id.clone() }, CacheOption::BySize).finish()
                }
                CardImage::None => Container::new(icon(Icon::File, style.muted, small))
                    .with_background_color(fade(style.text, 0.06))
                    .finish(),
            };
            let border = if mouse.is_hovered() {
                style.link
            } else {
                style.border
            };
            Flex::column()
                .with_spacing(2.)
                .with_child(
                    Container::new(
                        ConstrainedBox::new(picture)
                            .with_width(width)
                            .with_height(height)
                            .finish(),
                    )
                    .with_border(Border::all(1.).with_border_color(border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
                )
                .with_child(
                    ConstrainedBox::new(
                        Text::new_inline(caption.clone(), style.font, small)
                            .with_color(style.muted)
                            .finish(),
                    )
                    .with_max_width(width.max(160.))
                    .finish(),
                )
                .finish()
        });
        return hoverable
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| on_open(ctx))
            .finish();
    }
    let kind = card.kind;
    let name = card.info.name.clone();
    let cancel = downloading.then(|| {
        tooltip_button(
            cancel_state,
            cancel_tooltip,
            ButtonTooltipPosition::Above,
            move |over| icon(Icon::X, if over { style.text } else { style.muted }, small),
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| on_cancel(ctx))
        .finish()
    });
    let hoverable = Hoverable::new(state, move |mouse| {
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(8.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(icon(kind_icon(kind), style.muted, style.size + 2.))
            .with_child(
                Expanded::new(
                    1.,
                    Flex::column()
                        .with_child(
                            Text::new_inline(name.clone(), style.font, style.size - 1.)
                                .with_color(style.text)
                                .with_style(Properties::default().weight(Weight::Medium))
                                .finish(),
                        )
                        .with_child(
                            Text::new_inline(detail.clone(), style.font, small)
                                .with_color(if failed { style.error } else { style.muted })
                                .finish(),
                        )
                        .finish(),
                )
                .finish(),
            );
        let background = if mouse.is_hovered() {
            fade(style.text, 0.05)
        } else {
            ColorU::transparent_black()
        };
        ConstrainedBox::new(
            Container::new(row.finish())
                .with_horizontal_padding(10.)
                .with_vertical_padding(6.)
                .with_background_color(background)
                .with_border(Border::all(1.).with_border_color(style.border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish(),
        )
        .with_width(CARD_WIDTH)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| on_open(ctx))
    .finish();
    match cancel {
        None => hoverable,
        Some(cancel) => Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(4.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(hoverable)
            .with_child(cancel)
            .finish(),
    }
}

#[cfg(test)]
#[path = "file_cards_tests.rs"]
mod tests;
