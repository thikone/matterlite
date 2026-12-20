// SPDX-License-Identifier: AGPL-3.0-only

//! Viewers for files from chats (MatterLite.md §14), built on `warp_editor`: rendered Markdown
//! and Jupyter notebooks, highlighted code (with line numbers, scrolling sideways) and plain
//! text, with find (Ctrl+F), go to line (Ctrl+G) and links. Read-only; editing comes in M6
//! step 6.

pub mod download;
pub mod file_type;
pub mod gutter;
pub mod model;
pub mod settings;
pub mod styles;
pub mod view;

pub use file_type::{FileViewKind, file_view_kind};
pub use model::{DocumentFormat, EditKey, FileViewModel};
pub use settings::FileViewSettings;
pub use view::{FileView, FileViewAction, FileViewEvent, init};
