// SPDX-License-Identifier: AGPL-3.0-only

//! Sense: topic segments, topics and titles of a chat (MatterLite-Sense.md).
//!
//! A port of the Python prototype in `sense/`, stage by stage: message text and terms
//! ([`text`]), message vectors ([`vectors`], and from the bundled model: [`embedding`]),
//! segmentation ([`segment`]), the user's corrections ([`corrections`]), topics and episodes
//! ([`topics`]), titles ([`keyphrases`]), the user's label sets ([`labels`]), and the whole
//! run for one chat ([`chat`]). Headless: no UI; the model is read from its folder.

pub mod chat;
pub mod corrections;
pub mod embedding;
pub mod keyphrases;
pub mod labels;
pub mod llm;
pub mod message;
pub mod metrics;
pub mod model;
pub mod segment;
pub mod spm;
pub mod stored;
pub mod text;
pub mod topics;
pub mod vectors;

pub use chat::{
    ChatSense, Level, Segment, SegmentInfo, TitleSource, Topic, analyse, analyse_words,
};
pub use corrections::{Correction, CorrectionKind, Corrections, LabelChoice};
pub use labels::{Label, LabelProblem, LabelSet};
pub use message::Message;
pub use model::{ChatModel, LlmSegments, LlmTopics, Source};
pub use segment::Params;
pub use stored::{StoredChat, StoredSegment, StoredTopic};
pub use topics::{Episode, Span};
pub use vectors::Rows;
