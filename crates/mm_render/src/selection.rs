// SPDX-License-Identifier: AGPL-3.0-only

//! A message's text as shown, and the part of a message a selection covers (ReportedIssues.md
//! CHAT-002).
//!
//! A document is drawn as leaves: a run of inline spans (a paragraph, a heading, a table cell),
//! a code block or a formula block. They are numbered in reading order ([`Leaves`]), and a
//! selection names characters of their text as shown ([`Selected`]). [`MessageDoc::slice`]
//! cuts a document down to them, keeping the blocks around what is left, so the selected part
//! can be copied as text, Markdown or HTML like a whole message.

use std::borrow::Cow;
use std::ops::Range;

use crate::doc::{
    Block, CodeBlock, CodeSpan, EmojiRef, ListItem, MessageDoc, Span, SpanKind, Table,
};

/// Characters of a leaf's text as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selected {
    pub leaf: usize,
    pub chars: Range<usize>,
}

/// Numbers a document's leaves as they are met in reading order: whoever walks a document
/// (drawing it, cutting it) takes the next number for each run of inline spans, code block and
/// formula block, a table's header cells before its rows' cells.
#[derive(Debug, Default)]
pub struct Leaves(usize);

impl Leaves {
    /// The number of the leaf met now.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> usize {
        self.0 += 1;
        self.0 - 1
    }
}

impl Span {
    /// The span's text as shown: a line break as one, a system emoji as its character (a
    /// custom one as `:name:`), an image as its alt text or address, else its text.
    pub fn shown(&self) -> Cow<'_, str> {
        match &self.kind {
            SpanKind::LineBreak => Cow::Borrowed("\n"),
            SpanKind::Emoji(EmojiRef::System { name, .. }) => match mm_emoji::by_name(name) {
                Some(emoji) => Cow::Borrowed(emoji.text.as_str()),
                None => Cow::Borrowed(self.text.as_str()),
            },
            SpanKind::Emoji(EmojiRef::Custom { name }) => Cow::Owned(format!(":{name}:")),
            SpanKind::Image { url, .. } if self.text.is_empty() => Cow::Borrowed(url.as_str()),
            _ => Cow::Borrowed(self.text.as_str()),
        }
    }

    /// Whether the span is selected whole or not at all: what isn't drawn as its own text.
    fn is_atom(&self) -> bool {
        matches!(
            self.kind,
            SpanKind::LineBreak | SpanKind::Emoji(_) | SpanKind::Image { .. } | SpanKind::Math
        )
    }
}

impl CodeBlock {
    /// The code as shown: its lines.
    pub fn shown(&self) -> String {
        self.lines
            .iter()
            .map(|line| {
                line.iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The selected characters of the leaves, to ask about one at a time.
struct Cut<'a> {
    selected: &'a [Selected],
    leaves: Leaves,
}

impl Cut<'_> {
    /// The selected ranges of the leaf met now.
    fn next(&mut self) -> Vec<Range<usize>> {
        let leaf = self.leaves.next();
        self.selected
            .iter()
            .filter(|selected| selected.leaf == leaf && !selected.chars.is_empty())
            .map(|selected| selected.chars.clone())
            .collect()
    }

    /// The selected part of a run of spans; a span that isn't drawn as its own text is kept
    /// whole when touched.
    fn spans(&mut self, spans: &[Span]) -> Vec<Span> {
        let ranges = self.next();
        let mut kept = Vec::new();
        let mut at = 0;
        for span in spans {
            let shown = span.shown();
            let length = shown.chars().count();
            let (start, end) = (at, at + length);
            at = end;
            if span.is_atom() {
                if ranges
                    .iter()
                    .any(|range| range.start < end && start < range.end)
                {
                    kept.push(span.clone());
                }
                continue;
            }
            let text: String = shown
                .chars()
                .enumerate()
                .filter(|(index, _)| ranges.iter().any(|range| range.contains(&(start + index))))
                .map(|(_, character)| character)
                .collect();
            if !text.is_empty() {
                kept.push(Span {
                    text,
                    ..span.clone()
                });
            }
        }
        kept
    }

    fn blocks(&mut self, blocks: &[Block]) -> Vec<Block> {
        let mut kept: Vec<Block> = Vec::new();
        // a rule stays between two kept blocks
        let mut rule = false;
        for block in blocks {
            let block = match block {
                Block::Paragraph(spans) => {
                    Some(Block::Paragraph(self.spans(spans))).filter(|block| !is_empty(block))
                }
                Block::Heading { level, spans } => Some(Block::Heading {
                    level: *level,
                    spans: self.spans(spans),
                })
                .filter(|block| !is_empty(block)),
                Block::Quote(blocks) => {
                    Some(Block::Quote(self.blocks(blocks))).filter(|block| !is_empty(block))
                }
                Block::List { start, items } => self.list(*start, items),
                Block::Code(code) => self.code(code),
                Block::Math(tex) => (!self.next().is_empty()).then(|| Block::Math(tex.clone())),
                Block::Table(table) => self.table(table),
                Block::Rule => {
                    rule = !kept.is_empty();
                    None
                }
            };
            if let Some(block) = block {
                if std::mem::take(&mut rule) {
                    kept.push(Block::Rule);
                }
                kept.push(block);
            }
        }
        kept
    }

    /// The items with something selected; a numbered list goes on from its first kept item.
    fn list(&mut self, start: Option<usize>, items: &[ListItem]) -> Option<Block> {
        let mut first = None;
        let mut kept = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let blocks = self.blocks(&item.blocks);
            if !blocks.is_empty() {
                first.get_or_insert(index);
                kept.push(ListItem {
                    task: item.task,
                    blocks,
                });
            }
        }
        Some(Block::List {
            start: start.map(|start| start + first.unwrap_or(0)),
            items: kept,
        })
        .filter(|block| !is_empty(block))
    }

    /// The selected characters of the code, on their lines.
    fn code(&mut self, code: &CodeBlock) -> Option<Block> {
        let ranges = self.next();
        let mut lines = Vec::new();
        let mut at = 0;
        for line in &code.lines {
            let mut kept = Vec::new();
            for span in line {
                let text: String = span
                    .text
                    .chars()
                    .enumerate()
                    .filter(|(index, _)| ranges.iter().any(|range| range.contains(&(at + index))))
                    .map(|(_, character)| character)
                    .collect();
                at += span.text.chars().count();
                if !text.is_empty() {
                    kept.push(CodeSpan {
                        text,
                        highlight: span.highlight,
                    });
                }
            }
            // the line's break
            let through = ranges.iter().any(|range| range.contains(&at));
            at += 1;
            if !kept.is_empty() || (through && !lines.is_empty()) {
                lines.push(kept);
            }
        }
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        (!lines.is_empty()).then(|| {
            Block::Code(CodeBlock {
                language: code.language.clone(),
                lines,
            })
        })
    }

    /// The rows with something selected, under the header (its selected part); one cell's
    /// selection alone is a paragraph.
    fn table(&mut self, table: &Table) -> Option<Block> {
        let header: Vec<Vec<Span>> = table.header.iter().map(|cell| self.spans(cell)).collect();
        let rows: Vec<Vec<Vec<Span>>> = table
            .rows
            .iter()
            .map(|row| row.iter().map(|cell| self.spans(cell)).collect())
            .filter(|row: &Vec<Vec<Span>>| row.iter().any(|cell| !cell.is_empty()))
            .collect();
        let mut cells = header.iter().chain(rows.iter().flatten());
        let mut touched = cells.by_ref().filter(|cell| !cell.is_empty());
        match (touched.next(), touched.next()) {
            (None, _) => None,
            (Some(cell), None) => Some(Block::Paragraph(cell.clone())),
            _ => Some(Block::Table(Table {
                alignments: table.alignments.clone(),
                header,
                rows,
            })),
        }
    }
}

fn is_empty(block: &Block) -> bool {
    match block {
        Block::Paragraph(spans) | Block::Heading { spans, .. } => spans.is_empty(),
        Block::Quote(blocks) => blocks.is_empty(),
        Block::List { items, .. } => items.is_empty(),
        _ => false,
    }
}

impl MessageDoc {
    /// The part of the document `selected` covers, in its blocks: a paragraph's selected
    /// words, the list items and table rows with something selected, the selected lines of a
    /// code block.
    pub fn slice(&self, selected: &[Selected]) -> MessageDoc {
        let mut cut = Cut {
            selected,
            leaves: Leaves::default(),
        };
        MessageDoc {
            blocks: cut.blocks(&self.blocks),
            jumbo_emoji: false,
        }
    }

    /// How many leaves the document has.
    pub fn leaves(&self) -> usize {
        let mut cut = Cut {
            selected: &[],
            leaves: Leaves::default(),
        };
        cut.blocks(&self.blocks);
        cut.leaves.0
    }

    /// The message's text as shown, block by block on lines of their own: no Markdown, list
    /// items behind their bullets or numbers, a table's cells apart by tabs.
    pub fn text_as_shown(&self) -> String {
        let mut lines = Vec::new();
        blocks_text(&self.blocks, "", &mut lines);
        lines.join("\n")
    }
}

fn spans_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.shown()).collect()
}

/// The blocks' lines, each behind `indent`.
fn blocks_text(blocks: &[Block], indent: &str, lines: &mut Vec<String>) {
    let mut push = |text: &str| {
        lines.extend(text.split('\n').map(|line| format!("{indent}{line}")));
    };
    for block in blocks {
        match block {
            Block::Paragraph(spans) | Block::Heading { spans, .. } => push(&spans_text(spans)),
            Block::Quote(blocks) => {
                let mut inner = Vec::new();
                blocks_text(blocks, "", &mut inner);
                push(&inner.join("\n"));
            }
            Block::List { start, items } => {
                for (index, item) in items.iter().enumerate() {
                    let marker = match (item.task, start) {
                        (Some(true), _) => "[x] ".to_owned(),
                        (Some(false), _) => "[ ] ".to_owned(),
                        (None, Some(start)) => format!("{}. ", start + index),
                        (None, None) => "• ".to_owned(),
                    };
                    let mut inner = Vec::new();
                    blocks_text(&item.blocks, "", &mut inner);
                    // the item's first line behind its marker, the others under its text
                    let pad = " ".repeat(marker.chars().count());
                    for (line, text) in inner.iter().enumerate() {
                        let lead = if line == 0 { &marker } else { &pad };
                        push(&format!("{lead}{text}"));
                    }
                }
            }
            Block::Code(code) => push(&code.shown()),
            Block::Math(tex) => push(tex),
            Block::Table(table) => {
                for row in std::iter::once(&table.header).chain(&table.rows) {
                    let cells: Vec<String> = row.iter().map(|cell| spans_text(cell)).collect();
                    push(&cells.join("\t"));
                }
            }
            Block::Rule => push("---"),
        }
    }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
