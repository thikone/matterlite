// SPDX-License-Identifier: AGPL-3.0-only

//! HTML to text with `html5ever`'s tokenizer: the text between tags, a line break after
//! block elements, nothing from scripts or styles.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

use crate::Sink;

const BLOCKS: &[&str] = &[
    "p",
    "div",
    "br",
    "li",
    "ul",
    "ol",
    "dl",
    "dt",
    "dd",
    "tr",
    "table",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "pre",
    "blockquote",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "aside",
    "main",
    "hr",
    "title",
    "figcaption",
    "form",
    "address",
    "details",
    "summary",
];

/// Elements whose text isn't shown.
const HIDDEN: &[&str] = &["script", "style", "noscript", "template"];

struct Collector {
    sink: RefCell<Sink>,
    /// How many hidden elements are open.
    hidden: RefCell<usize>,
}

impl Collector {
    fn tag(&self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        if HIDDEN.contains(&name) {
            let mut hidden = self.hidden.borrow_mut();
            match tag.kind {
                TagKind::StartTag if !tag.self_closing => *hidden += 1,
                TagKind::EndTag => *hidden = hidden.saturating_sub(1),
                TagKind::StartTag => {}
            }
        }
        if BLOCKS.contains(&name) {
            self.sink.borrow_mut().newline();
        } else if (name == "td" || name == "th") && tag.kind == TagKind::EndTag {
            self.sink.borrow_mut().push("\t");
        }
        if tag.kind == TagKind::StartTag {
            match name {
                // As the tree builder does: their contents aren't markup.
                "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                "style" | "noscript" | "xmp" | "iframe" | "noembed" | "noframes" => {
                    return TokenSinkResult::RawData(RawKind::Rawtext);
                }
                "textarea" | "title" => return TokenSinkResult::RawData(RawKind::Rcdata),
                _ => {}
            }
        }
        TokenSinkResult::Continue
    }
}

impl TokenSink for Collector {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) => return self.tag(&tag),
            Token::CharacterTokens(text) if *self.hidden.borrow() == 0 => {
                self.sink.borrow_mut().push(&text);
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(crate) fn extract(html: &str, sink: &mut Sink) -> Result<(), String> {
    let collector = Collector {
        sink: RefCell::new(std::mem::replace(sink, Sink::new(0))),
        hidden: RefCell::new(0),
    };
    let tokenizer = Tokenizer::new(collector, TokenizerOpts::default());
    let queue = BufferQueue::default();
    queue.push_back(StrTendril::from(html));
    let _ = tokenizer.feed(&queue);
    tokenizer.end();
    *sink = tokenizer.sink.sink.into_inner();
    Ok(())
}
