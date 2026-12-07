// SPDX-License-Identifier: AGPL-3.0-only

//! Language models for Sense (MatterLite-Sense.md §10): the two protocols, the prompts and
//! their inputs, and reading the answers (`sense/llm.py`, `sense/llm_compare.py`,
//! `sense/fixed_labels.py`). Headless and without I/O: `mm_sync` sends the requests built
//! here and hands the responses back.
//!
//! - **OpenAI-compatible** (LM Studio, Ollama, llama.cpp server, vLLM, cloud services):
//!   `POST <url>/chat/completions` with `response_format: json_schema`. Some local servers
//!   put the answer in `reasoning_content` instead of `content`, sometimes with text around
//!   the JSON; both are read.
//! - **Anthropic**: `POST <url>/v1/messages` (`url` defaults to `https://api.anthropic.com`),
//!   `anthropic-version: 2026-10-21`, JSON output through `output_config.format`.
//!
//! Every answer is constrained by a JSON schema and cached by [`Prompt::key`]: a hash of the
//! endpoint's model and everything the prompt says.

use std::fmt;

use serde_json::{Value, json};

use crate::chat::{ChatSense, TitleSource};
use crate::message::Message;
use crate::topics::Span;

/// The API version sent to Anthropic.
pub const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Anthropic's endpoint when the URL is left empty.
pub const ANTHROPIC_URL: &str = "https://api.anthropic.com";
/// The model used on Anthropic when none is set.
pub const ANTHROPIC_MODEL: &str = "claude-opus-5-5";

/// How an endpoint is spoken to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    OpenAi,
    Anthropic,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Protocol::OpenAi => "openai",
            Protocol::Anthropic => "anthropic",
        }
    }
}

/// A language model endpoint (`sense.llm_*` settings, the key from secure storage).
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub protocol: Protocol,
    /// The base URL: `http://localhost:1234/v1` for an OpenAI-compatible server; empty for
    /// Anthropic's own.
    pub url: String,
    pub model: String,
    pub api_key: Option<String>,
}

impl fmt::Debug for Endpoint {
    // Never the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Endpoint")
            .field("protocol", &self.protocol)
            .field("url", &self.url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .finish()
    }
}

impl Endpoint {
    /// The base URL, Anthropic's when empty, without a trailing slash.
    pub fn base(&self) -> String {
        let url = self.url.trim().trim_end_matches('/');
        match (self.protocol, url.is_empty()) {
            (Protocol::Anthropic, true) => ANTHROPIC_URL.to_owned(),
            _ => url.to_owned(),
        }
    }

    /// The model asked for, Anthropic's default when empty.
    pub fn model_name(&self) -> String {
        match (self.protocol, self.model.trim().is_empty()) {
            (Protocol::Anthropic, true) => ANTHROPIC_MODEL.to_owned(),
            _ => self.model.trim().to_owned(),
        }
    }

    /// What the user consents to send chat text to: the endpoint's address (a new address
    /// asks again).
    pub fn consent_id(&self) -> String {
        format!("{}:{}", self.protocol.as_str(), self.base())
    }

    /// The name answers are cached and shown under: "openai:qwen3", "anthropic:claude-…".
    pub fn model_id(&self) -> String {
        format!("{}:{}", self.protocol.as_str(), self.model_name())
    }

    /// The task's output cap: segmentation windows get 4k tokens, everything else 8k
    /// (`LmStudio.ask`), so a looping local model can't run for hours.
    pub fn max_tokens(&self, task: Task) -> u32 {
        match task {
            Task::Title | Task::TopicName => 256,
            Task::Segments => 4096,
            Task::Labels | Task::Suggest | Task::Grouping => 8192,
        }
    }

    /// Segments per labelling call: 250, or 100 on an OpenAI-compatible (usually local)
    /// server, where 250 rows with excerpts overflow a 32k context (`by_llm`).
    pub fn label_batch(&self) -> usize {
        match self.protocol {
            Protocol::OpenAi => 100,
            Protocol::Anthropic => 250,
        }
    }
}

/// What a prompt is for (its output cap and how its answer is read).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Task {
    Title,
    TopicName,
    Labels,
    Suggest,
    Segments,
    Grouping,
}

/// One question to a model: instructions, the input, and the JSON schema of the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    pub task: Task,
    pub system: String,
    pub user: String,
    pub schema: Value,
}

impl Prompt {
    /// The cache key of this prompt's answer from `endpoint`'s model: two 64-bit FNV-1a
    /// hashes (different offsets) of everything the answer depends on, as hex.
    pub fn key(&self, endpoint: &Endpoint) -> String {
        let text = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}",
            endpoint.model_id(),
            self.system,
            self.user,
            self.schema
        );
        let hash = |offset: u64| {
            text.bytes().fold(offset, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            })
        };
        format!(
            "{:016x}{:016x}",
            hash(0xcbf2_9ce4_8422_2325),
            hash(0x6c62_272e_07bb_0142)
        )
    }
}

/// An HTTP request for an endpoint: URL, headers, JSON body. The caller sends it.
#[derive(Clone, PartialEq)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl fmt::Debug for HttpRequest {
    // Neither the key nor the chat text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HttpRequest({})", self.url)
    }
}

/// The request asking `endpoint` the `prompt`.
pub fn request(endpoint: &Endpoint, prompt: &Prompt) -> HttpRequest {
    let base = endpoint.base();
    let max_tokens = endpoint.max_tokens(prompt.task);
    let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
    match endpoint.protocol {
        Protocol::OpenAi => {
            if let Some(key) = endpoint.api_key.as_ref().filter(|k| !k.is_empty()) {
                headers.push(("authorization".to_owned(), format!("Bearer {key}")));
            }
            HttpRequest {
                url: format!("{base}/chat/completions"),
                headers,
                body: json!({
                    "model": endpoint.model_name(),
                    "messages": [
                        {"role": "system", "content": prompt.system},
                        {"role": "user", "content": prompt.user},
                    ],
                    "response_format": {
                        "type": "json_schema",
                        "json_schema": {"name": "answer", "strict": true, "schema": prompt.schema},
                    },
                    "temperature": 0,
                    "max_tokens": max_tokens,
                }),
            }
        }
        Protocol::Anthropic => {
            if let Some(key) = endpoint.api_key.as_ref().filter(|k| !k.is_empty()) {
                headers.push(("x-api-key".to_owned(), key.clone()));
            }
            headers.push(("anthropic-version".to_owned(), ANTHROPIC_VERSION.to_owned()));
            HttpRequest {
                url: format!("{base}/v1/messages"),
                headers,
                body: json!({
                    "model": endpoint.model_name(),
                    "max_tokens": max_tokens,
                    "system": prompt.system,
                    "messages": [{"role": "user", "content": prompt.user}],
                    "output_config": {
                        "format": {"type": "json_schema", "schema": prompt.schema},
                    },
                }),
            }
        }
    }
}

/// A model's answer and what it cost.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub data: Value,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

/// Why a response gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmError {
    /// The model stopped: the output cap, or a refusal.
    Stopped(String),
    /// No JSON object in the answer.
    NoJson,
    /// The response isn't shaped as the protocol's.
    Unexpected(String),
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LlmError::Stopped(reason) => write!(f, "the model stopped ({reason})"),
            LlmError::NoJson => write!(f, "no JSON in the answer"),
            LlmError::Unexpected(what) => write!(f, "unexpected response: {what}"),
        }
    }
}

impl std::error::Error for LlmError {}

/// The answer in a successful response's body.
pub fn parse_response(protocol: Protocol, body: &Value) -> Result<Answer, LlmError> {
    let tokens = |a: &str, b: &str| -> (u64, u64) {
        let usage = &body["usage"];
        (
            usage[a].as_u64().unwrap_or(0),
            usage[b].as_u64().unwrap_or(0),
        )
    };
    let (text, (tokens_in, tokens_out)) = match protocol {
        Protocol::OpenAi => {
            let choice = &body["choices"][0];
            let message = &choice["message"];
            if message.is_null() {
                return Err(LlmError::Unexpected("no choices".to_owned()));
            }
            let text = [&message["content"], &message["reasoning_content"]]
                .into_iter()
                .filter_map(Value::as_str)
                .find(|text| !text.trim().is_empty())
                .unwrap_or_default();
            if text.is_empty() && choice["finish_reason"].as_str() == Some("length") {
                return Err(LlmError::Stopped("length".to_owned()));
            }
            (
                text.to_owned(),
                tokens("prompt_tokens", "completion_tokens"),
            )
        }
        Protocol::Anthropic => {
            let stop = body["stop_reason"].as_str().unwrap_or_default();
            if matches!(stop, "refusal" | "max_tokens") {
                return Err(LlmError::Stopped(stop.to_owned()));
            }
            let Some(blocks) = body["content"].as_array() else {
                return Err(LlmError::Unexpected("no content".to_owned()));
            };
            let text: String = blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect();
            (text, tokens("input_tokens", "output_tokens"))
        }
    };
    Ok(Answer {
        data: json_in(&text).ok_or(LlmError::NoJson)?,
        tokens_in,
        tokens_out,
    })
}

/// The JSON object in `text`: all of it, else from its first `{` to its last `}`.
fn json_in(text: &str) -> Option<Value> {
    if let Ok(value @ Value::Object(_)) = serde_json::from_str(text.trim()) {
        return Some(value);
    }
    let (start, end) = (text.find('{')?, text.rfind('}')?);
    (start < end)
        .then(|| serde_json::from_str(&text[start..=end]).ok())
        .flatten()
        .filter(Value::is_object)
}

// ---------------------------------------------------------------------------------------------
// Titles and topic names (`sense/llm.py`)
// ---------------------------------------------------------------------------------------------

const TITLE_SYSTEM: &str = "You name the parts of a chat, like the chapters of a book.";

const TITLE_PROMPT: &str = "Below is an excerpt from a chat. Give it a short title (2 to 5 \
words) that names its subject, like a chapter title. Name the concrete subject (a device, a \
project, an event), not the mood. Use the language most of the excerpt is in.";

const TOPIC_PROMPT: &str = "These titles were grouped together because they are about related \
things. Name the group in 2 to 4 plain words, like a section heading. Name the shared subject; \
do not use words like chat, discussion, issues or updates. Use the language of the titles.";

fn name_schema(field: &str) -> Value {
    json!({
        "type": "object",
        "properties": {field: {"type": "string"}},
        "required": [field],
        "additionalProperties": false,
    })
}

/// The first word of a sender's name ("Ann" of "Ann Lee").
fn first_name(user: &str) -> &str {
    user.split_whitespace().next().unwrap_or("?")
}

/// Messages of `spans` as "Ann: text" lines (text cut at 300 characters), at most `limit`
/// characters in all (`llm.excerpt`).
pub fn excerpt(messages: &[Message], spans: &[Span], limit: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut size = 0;
    for span in spans {
        for m in &messages[span.start..span.end] {
            let text: String = m.text.chars().take(300).collect();
            let line = format!("{}: {}", first_name(&m.user), text);
            if size + line.chars().count() > limit {
                return lines.join("\n");
            }
            size += line.chars().count() + 1;
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// Asks for a segment's title from an excerpt of it and its keyphrases.
pub fn title_prompt(messages: &[Message], span: Span, keywords: &[String]) -> Prompt {
    Prompt {
        task: Task::Title,
        system: TITLE_SYSTEM.to_owned(),
        user: format!(
            "{TITLE_PROMPT}\n\n{}\n\nKeywords: {}",
            excerpt(messages, &[span], 1500),
            keywords.join(", ")
        ),
        schema: name_schema("title"),
    }
}

/// Asks for a topic's name from its segments' titles (a broad topic: its topics' names).
/// Naming a big topic from a few excerpts names one corner of it, so names are made from
/// titles (`Titler.name_topic`). Unlike the prototype, without keyphrases: a stored result
/// doesn't keep a topic's, and the question must stay the same after a restart.
pub fn topic_prompt(titles: &[String]) -> Prompt {
    let listing: Vec<String> = titles.iter().map(|t| format!("- {t}")).collect();
    Prompt {
        task: Task::TopicName,
        system: TITLE_SYSTEM.to_owned(),
        user: format!("{TOPIC_PROMPT}\n\n{}", listing.join("\n")),
        schema: name_schema("name"),
    }
}

/// Titles listed for a topic's name: of its largest segments.
const NAMED_FROM: usize = 12;

/// Puts the answers there are into `sense`: segment titles (not over the user's, nor for
/// segments too short for a title or already titled by the model's segmentation), then,
/// with `topics`, topic names (broad ones only without a label set).
/// Returns the questions still open: titles first, topic names once every title is in (they
/// are named from the titles), broad names once every topic is named. Questions asked twice
/// (the same excerpt, the same titles) are listed once.
pub fn apply_names(
    sense: &mut ChatSense,
    messages: &[Message],
    endpoint: &Endpoint,
    answer: &dyn Fn(&str) -> Option<Value>,
    topics: bool,
) -> Vec<Prompt> {
    let mut open = Vec::new();
    // Answered: the name, or none when the answer has none (asked once, not again).
    let named = |prompt: &Prompt| -> Option<Option<String>> {
        answer(&prompt.key(endpoint)).map(|a| Some(clean_name(&a)).filter(|n| !n.is_empty()))
    };
    for s in &mut sense.segments {
        if matches!(
            s.title_source,
            TitleSource::User | TitleSource::Text | TitleSource::Llm
        ) {
            continue;
        }
        let keywords: Vec<String> = s.analysed.title.split(" · ").map(str::to_owned).collect();
        let prompt = title_prompt(messages, s.span, &keywords);
        match named(&prompt) {
            Some(Some(title)) => {
                s.title = title;
                s.title_source = TitleSource::Llm;
            }
            Some(None) => {}
            None => open.push(prompt),
        }
    }
    if !open.is_empty() || !topics {
        return dedup(open, endpoint);
    }
    let largest = |segments: &[usize]| -> Vec<usize> {
        let mut by_size = segments.to_vec();
        by_size.sort_by_key(|&k| std::cmp::Reverse(sense.segments[k].span.len()));
        by_size.truncate(NAMED_FROM);
        by_size
    };
    let mut names = Vec::new();
    for (t, topic) in sense.specific.iter().enumerate() {
        if topic.segments.is_empty() || topic.by_user {
            continue;
        }
        let titles: Vec<String> = largest(&topic.segments)
            .into_iter()
            .map(|k| sense.segments[k].title.clone())
            .collect();
        let prompt = topic_prompt(&titles);
        match named(&prompt) {
            Some(Some(name)) => names.push((t, name)),
            Some(None) => {}
            None => open.push(prompt),
        }
    }
    for (t, name) in names {
        sense.specific[t].name = name;
    }
    if !open.is_empty() || sense.labels.is_some() {
        return dedup(open, endpoint);
    }
    let mut names = Vec::new();
    for (b, topic) in sense.broad.iter().enumerate() {
        if topic.segments.is_empty() {
            continue;
        }
        // Its specific topics, the largest first.
        let mut parts: Vec<(usize, &str)> = sense
            .specific
            .iter()
            .filter(|t| t.parent == Some(b) && !t.segments.is_empty() && !t.by_user)
            .map(|t| (t.messages, t.name.as_str()))
            .collect();
        parts.sort_by_key(|&(n, _)| std::cmp::Reverse(n));
        let titles: Vec<String> = parts
            .iter()
            .take(NAMED_FROM)
            .map(|(_, name)| (*name).to_owned())
            .collect();
        if titles.is_empty() {
            continue;
        }
        let prompt = topic_prompt(&titles);
        match named(&prompt) {
            Some(Some(name)) => names.push((b, name)),
            Some(None) => {}
            None => open.push(prompt),
        }
    }
    for (b, name) in names {
        sense.broad[b].name = name;
    }
    dedup(open, endpoint)
}

fn dedup(prompts: Vec<Prompt>, endpoint: &Endpoint) -> Vec<Prompt> {
    let mut seen = std::collections::HashSet::new();
    prompts
        .into_iter()
        .filter(|p| seen.insert(p.key(endpoint)))
        .collect()
}

/// The title or name in an answer, tidied: markdown, quotes and a "Title:" prefix go, words
/// joined by `_` or `-` get spaces, at most six words (`llm.clean`). Empty when there is none.
pub fn clean_name(answer: &Value) -> String {
    let raw = ["title", "name"]
        .iter()
        .find_map(|k| answer[*k].as_str())
        .unwrap_or_default();
    // "**Title:** …": the label and what surrounds it go (not "Names of …").
    let mut text = raw.trim();
    let stripped = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    for prefix in ["title", "name"] {
        let rest = stripped.get(prefix.len()..).unwrap_or_default();
        if stripped
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            && rest.starts_with(|c: char| !c.is_alphanumeric())
        {
            text = rest.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '"' && c != '«');
        }
    }
    let line = text.lines().next().unwrap_or_default();
    let mut line = line
        .trim()
        .trim_matches(|c| matches!(c, '*' | '"' | '\'' | '“' | '”' | '«' | '»' | '`'))
        .trim()
        .to_owned();
    if !line.contains(' ') {
        line = line.replace(['_', '-'], " ");
    }
    line.split_whitespace()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Labels and suggestions (`sense/fixed_labels.py`)
// ---------------------------------------------------------------------------------------------

const ASSIGN_SYSTEM: &str = "You file the segments of a chat under labels the user chose.
Give every segment exactly one label from the list. Use the catch-all label only when no other label fits.";

const SUGGEST_SYSTEM: &str = "The user files the segments of a chat under their own labels. The segments below did not fit any of them.
Propose up to 6 new labels that would cover most of these segments, each with a short description in the style of the existing ones, and the ids of the segments it would take.
Do not propose labels that overlap the existing ones; leave segments that are one-offs or small talk out.";

/// Other messages a labelling row shows besides the first (`DETAIL`: Haiku 0.47 with names,
/// 0.58 with descriptions, 0.69 with both and three messages).
const DETAIL: usize = 3;

/// The UTC date of `ms` since the epoch, "2026-11-09".
fn date(ms: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn one_line(text: &str, max: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

/// One row per segment `k`: "k | date | size | title | first message", and with `detail`
/// that many of its longest other messages in time order (`_listing`). Titles are the
/// analysis's, so a question doesn't wait for the model's titles.
fn listing(sense: &ChatSense, messages: &[Message], ids: &[usize], detail: usize) -> String {
    let rows: Vec<String> = ids
        .iter()
        .map(|&k| {
            let s = &sense.segments[k];
            let span = s.span;
            let mut row = format!(
                "{k} | {} | {} msgs | {} | {}",
                date(messages[span.start].at),
                span.len(),
                one_line(&s.analysed.title, 120),
                one_line(&messages[span.start].text, 120)
            );
            if detail > 0 {
                let mut longest: Vec<usize> = (span.start + 1..span.end).collect();
                longest.sort_by_key(|&i| {
                    std::cmp::Reverse(crate::text::word_count(&messages[i].text))
                });
                longest.truncate(detail);
                longest.sort_unstable();
                let more: Vec<String> = longest
                    .iter()
                    .map(|&i| one_line(&messages[i].text, 100))
                    .collect();
                if !more.is_empty() {
                    row.push_str(&format!(" | {}", more.join(" / ")));
                }
            }
            row
        })
        .collect();
    let head = if detail > 0 {
        "id | date | size | title | first message | other messages"
    } else {
        "id | date | size | title | first message"
    };
    format!("Segments ({head}):\n{}", rows.join("\n"))
}

/// The labels as the prompts list them: "- name: description".
fn label_lines(set: &crate::labels::LabelSet) -> String {
    set.labels
        .iter()
        .map(|l| {
            if l.description.trim().is_empty() {
                format!("- {}", l.name)
            } else {
                format!("- {}: {}", l.name, l.description.trim())
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The questions labelling the chat's segments with its label set: batches of
/// [`Endpoint::label_batch`] segments in order, so a new segment at the end changes only the
/// last batch's question. Each row shows its title, first message and three longest others.
pub fn label_prompts(
    sense: &ChatSense,
    messages: &[Message],
    set: &crate::labels::LabelSet,
    endpoint: &Endpoint,
) -> Vec<Prompt> {
    let names: Vec<&str> = set.labels.iter().map(|l| l.name.as_str()).collect();
    let schema = json!({
        "type": "object",
        "properties": {
            "assignments": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "segment": {"type": "integer"},
                        "label": {"type": "string", "enum": names},
                    },
                    "required": ["segment", "label"],
                    "additionalProperties": false,
                },
            },
        },
        "required": ["assignments"],
        "additionalProperties": false,
    });
    let ids: Vec<usize> = (0..sense.segments.len()).collect();
    ids.chunks(endpoint.label_batch().max(1))
        .map(|batch| Prompt {
            task: Task::Labels,
            system: ASSIGN_SYSTEM.to_owned(),
            user: format!(
                "Labels:\n{}\n\n{}",
                label_lines(set),
                listing(sense, messages, batch, DETAIL)
            ),
            schema: schema.clone(),
        })
        .collect()
}

/// The labels a labelling answer gives: (segment, label position), for segments of
/// `0..segments` and labels of the set.
pub fn read_labels(
    answer: &Value,
    set: &crate::labels::LabelSet,
    segments: usize,
) -> Vec<(usize, usize)> {
    answer["assignments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let k = usize::try_from(a["segment"].as_u64()?).ok()?;
            let label = set.position(a["label"].as_str()?)?;
            (k < segments).then_some((k, label))
        })
        .collect()
}

/// A label the model proposes for the catch-all's segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub name: String,
    pub description: String,
    /// The segments it would take.
    pub segments: Vec<usize>,
}

/// The question asking for new labels for the catch-all's segments; none when it has none.
pub fn suggest_prompt(
    sense: &ChatSense,
    messages: &[Message],
    set: &crate::labels::LabelSet,
) -> Option<Prompt> {
    let catch_all = set.catch_all()?;
    let other: Vec<usize> = (0..sense.segments.len())
        .filter(|&k| sense.segments[k].broad == catch_all)
        .collect();
    if other.is_empty() {
        return None;
    }
    Some(Prompt {
        task: Task::Suggest,
        system: SUGGEST_SYSTEM.to_owned(),
        user: format!(
            "Existing labels:\n{}\n\n{}",
            label_lines(set),
            listing(sense, messages, &other, 0)
        ),
        schema: json!({
            "type": "object",
            "properties": {
                "labels": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string"},
                            "description": {"type": "string"},
                            "segments": {"type": "array", "items": {"type": "integer"}},
                        },
                        "required": ["name", "description", "segments"],
                        "additionalProperties": false,
                    },
                },
            },
            "required": ["labels"],
            "additionalProperties": false,
        }),
    })
}

/// The suggestions in an answer: at most six, named, not the name of an existing label.
pub fn read_suggestions(answer: &Value, set: &crate::labels::LabelSet) -> Vec<Suggestion> {
    answer["labels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let name = clean_name(&json!({"name": l["name"].as_str()?}));
            let taken = set
                .labels
                .iter()
                .any(|existing| existing.name.eq_ignore_ascii_case(&name));
            (!name.is_empty() && !taken).then(|| Suggestion {
                name,
                description: l["description"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                segments: l["segments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|k| usize::try_from(k.as_u64()?).ok())
                    .collect(),
            })
        })
        .take(6)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Segmentation and grouping (`sense/llm_compare.py`)
// ---------------------------------------------------------------------------------------------

const SEG_SYSTEM: &str = "You split a chat log into topic segments, to build a table of contents for it.
A segment is a run of consecutive messages about one subject. Start a new segment where the subject changes.
- A short side remark (a few messages) inside a subject that then continues does not start a segment.
- A long pause often starts a new subject, but not always: the next day may continue the same one.
- Greetings and small talk belong to the subject they lead into, or form their own short segment.
For each segment give the index of its first message and a title of 2 to 5 words that names the concrete subject (a device, a bug, a plan, an event), not the mood. Use the language most of the messages are in.
List segments in order; the first one starts at the first message shown.";

const TOPIC_SYSTEM: &str = "You organise the segments of a chat into topics, for navigating the chat.
Put segments about the same subject into one topic, also when they are months apart, and put topics into 3 to 8 broad groups (for example work, hobbies, family).
Every segment belongs to exactly one topic. Name groups and topics in 2 to 4 plain words that name the subject, in the language of the titles.";

/// Messages per segmentation window.
pub const WINDOW: usize = 250;
/// A chat's last window is asked once this quiet (ms), else only when it is full: a chat
/// in progress doesn't ask again at every message.
pub const SETTLED: i64 = 24 * 3600 * 1000;

/// Consecutive windows of about `size` messages, each cut at the longest pause between
/// 0.8 and 1.2 × `size`, so conversations are rarely split (`windows`).
pub fn windows(messages: &[Message], size: usize) -> Vec<(usize, usize)> {
    let n = messages.len();
    let (mut out, mut a) = (Vec::new(), 0);
    while a < n {
        if n - a <= size * 12 / 10 {
            out.push((a, n));
            break;
        }
        let (lo, hi) = (a + size * 8 / 10, (a + size * 12 / 10).min(n - 1));
        // The gap after message i is at[i + 1] - at[i]; the first longest wins.
        let mut b = lo + 1;
        let mut longest = i64::MIN;
        for i in lo..hi {
            let gap = messages[i + 1].at - messages[i].at;
            if gap > longest {
                longest = gap;
                b = i + 1;
            }
        }
        out.push((a, b));
        a = b;
    }
    out
}

/// "index | time | sender | text" lines of messages `a..b`, text cut at 400 characters
/// (`render`; times in UTC).
fn render(messages: &[Message], a: usize, b: usize) -> String {
    let lines: Vec<String> = (a..b)
        .map(|i| {
            let m = &messages[i];
            let text: String = m.text.chars().take(400).collect();
            let cut = if m.text.chars().count() > 400 {
                " [...]"
            } else {
                ""
            };
            format!(
                "{i} | {} {} | {} | {}{cut}",
                date(m.at),
                clock(m.at),
                first_name(&m.user),
                one_line(&text, 400)
            )
        })
        .collect();
    format!(
        "Messages (index | time | sender | text):\n{}",
        lines.join("\n")
    )
}

/// "HH:MM" of `ms` in UTC.
fn clock(ms: i64) -> String {
    let minutes = ms.div_euclid(60_000).rem_euclid(1440);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Asks to split messages `a..b` into titled segments.
pub fn segment_prompt(messages: &[Message], a: usize, b: usize) -> Prompt {
    Prompt {
        task: Task::Segments,
        system: SEG_SYSTEM.to_owned(),
        user: render(messages, a, b),
        schema: json!({
            "type": "object",
            "properties": {
                "segments": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "start": {"type": "integer"},
                            "title": {"type": "string"},
                        },
                        "required": ["start", "title"],
                        "additionalProperties": false,
                    },
                },
            },
            "required": ["segments"],
            "additionalProperties": false,
        }),
    }
}

/// The segments a window's answer gives: (first message, title) in order, inside `a..b`,
/// starting at `a` (with the first title when the model didn't start there).
pub fn read_segments(answer: &Value, a: usize, b: usize) -> Vec<(usize, String)> {
    let mut got: Vec<(usize, String)> = answer["segments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let start = usize::try_from(s["start"].as_u64()?).ok()?;
            let title = clean_name(&json!({"title": s["title"].as_str().unwrap_or_default()}));
            (a <= start && start < b).then_some((start, title))
        })
        .collect();
    got.sort_by_key(|(start, _)| *start);
    got.dedup_by_key(|(start, _)| *start);
    if got.first().is_none_or(|(start, _)| *start != a) {
        let title = got.first().map(|(_, t)| t.clone()).unwrap_or_default();
        got.insert(0, (a, title));
    }
    got
}

/// Asks to group the segments (first messages `starts`, with `titles`) into topics and
/// broad groups.
pub fn grouping_prompt(
    messages: &[Message],
    starts: &[usize],
    titles: &[String],
    end: usize,
) -> Prompt {
    let rows: Vec<String> = starts
        .iter()
        .enumerate()
        .map(|(k, &s)| {
            let e = starts.get(k + 1).copied().unwrap_or(end);
            format!(
                "{k} | {} | {} msgs | {} | {}",
                date(messages[s].at),
                e - s,
                titles[k],
                one_line(&messages[s].text, 120)
            )
        })
        .collect();
    Prompt {
        task: Task::Grouping,
        system: TOPIC_SYSTEM.to_owned(),
        user: format!(
            "Segments (id | date | size | title | first message):\n{}",
            rows.join("\n")
        ),
        schema: json!({
            "type": "object",
            "properties": {
                "groups": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string"},
                            "topics": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "name": {"type": "string"},
                                        "segments": {"type": "array", "items": {"type": "integer"}},
                                    },
                                    "required": ["name", "segments"],
                                    "additionalProperties": false,
                                },
                            },
                        },
                        "required": ["name", "topics"],
                        "additionalProperties": false,
                    },
                },
            },
            "required": ["groups"],
            "additionalProperties": false,
        }),
    }
}

/// Topics of `n` segments from a grouping answer: per segment its broad group and topic,
/// with their names. Segments the model left out get a topic of their own (named by
/// `titles`) in an "Other" group (`run_model`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grouping {
    pub broad: Vec<usize>,
    pub specific: Vec<usize>,
    pub broad_names: Vec<String>,
    pub specific_names: Vec<String>,
}

pub fn read_grouping(answer: &Value, titles: &[String]) -> Grouping {
    let n = titles.len();
    let mut out = Grouping {
        broad: vec![usize::MAX; n],
        specific: vec![usize::MAX; n],
        ..Grouping::default()
    };
    for group in answer["groups"].as_array().into_iter().flatten() {
        let b = out.broad_names.len();
        out.broad_names.push(clean_name(
            &json!({"name": group["name"].as_str().unwrap_or_default()}),
        ));
        for topic in group["topics"].as_array().into_iter().flatten() {
            let t = out.specific_names.len();
            out.specific_names.push(clean_name(
                &json!({"name": topic["name"].as_str().unwrap_or_default()}),
            ));
            for k in topic["segments"].as_array().into_iter().flatten() {
                if let Some(k) = k.as_u64().and_then(|k| usize::try_from(k).ok())
                    && k < n
                    && out.specific[k] == usize::MAX
                {
                    out.broad[k] = b;
                    out.specific[k] = t;
                }
            }
        }
    }
    if out.specific.contains(&usize::MAX) {
        let b = out.broad_names.len();
        out.broad_names.push("Other".to_owned());
        for (k, title) in titles.iter().enumerate() {
            if out.specific[k] == usize::MAX {
                out.broad[k] = b;
                out.specific[k] = out.specific_names.len();
                out.specific_names.push(title.clone());
            }
        }
    }
    out
}

/// What the model said of a chat's segments, as far as it is answered: the messages its
/// windows cover, the segments starting there with their titles, and their topics once the
/// grouping is in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Segmentation {
    /// Messages `0..covered`.
    pub covered: usize,
    pub starts: Vec<usize>,
    pub titles: Vec<String>,
    pub grouping: Option<Grouping>,
}

/// The chat's segmentation questions and what their answers say: windows in order (the
/// last only once full or settled at `now`), then the grouping once every window is
/// answered. Returns the segmentation of the answered windows in a row from the start, and
/// the questions still open.
pub fn segmentation(
    messages: &[Message],
    endpoint: &Endpoint,
    answer: &dyn Fn(&str) -> Option<Value>,
    now: i64,
) -> (Segmentation, Vec<Prompt>) {
    let mut out = Segmentation::default();
    let mut open = Vec::new();
    let all = windows(messages, WINDOW);
    let settled = messages.last().is_some_and(|m| now - m.at >= SETTLED);
    let mut answered_in_a_row = true;
    for (w, &(a, b)) in all.iter().enumerate() {
        let last = w + 1 == all.len();
        if last && b - a < WINDOW && !settled {
            break;
        }
        let prompt = segment_prompt(messages, a, b);
        match answer(&prompt.key(endpoint)) {
            Some(data) if answered_in_a_row => {
                for (start, title) in read_segments(&data, a, b) {
                    out.starts.push(start);
                    out.titles.push(title);
                }
                out.covered = b;
            }
            Some(_) => {}
            None => {
                answered_in_a_row = false;
                open.push(prompt);
            }
        }
    }
    if open.is_empty() && !out.starts.is_empty() {
        let prompt = grouping_prompt(messages, &out.starts, &out.titles, out.covered);
        match answer(&prompt.key(endpoint)) {
            Some(data) => out.grouping = Some(read_grouping(&data, &out.titles)),
            None => open.push(prompt),
        }
    }
    (out, open)
}

#[cfg(test)]
#[path = "llm_tests.rs"]
mod tests;
