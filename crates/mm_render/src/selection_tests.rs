// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{ChannelInfo, Context, Lookup, UserInfo, render};

struct Known;

impl Lookup for Known {
    fn user(&self, _username: &str) -> Option<UserInfo> {
        None
    }

    fn channel(&self, _name: &str) -> Option<ChannelInfo> {
        None
    }

    fn custom_emoji(&self, name: &str) -> bool {
        name == "partyparrot"
    }
}

fn doc(message: &str) -> MessageDoc {
    render(message, &Context::new(&Known, "alice"))
}

fn selected(leaf: usize, chars: Range<usize>) -> Selected {
    Selected { leaf, chars }
}

const MESSAGE: &str = "# Plan\n\nShip **today** :tada: :partyparrot:\n\n1. one\n2. two `x`\n3. three\n\n> quoted\n> line\n\n```rust\nfn main() {\n    run();\n}\n```\n\n| A | B |\n|---|---|\n| a1 | b1 |\n| a2 | b2 |\n\n---\n\nend";

#[test]
fn the_text_as_shown_has_no_markdown() {
    // ReportedIssues.md CHAT-002: Copy text copies the text as shown
    assert_eq!(
        doc(MESSAGE).text_as_shown(),
        "Plan\nShip today \u{1F389} :partyparrot:\n1. one\n2. two x\n3. three\nquoted\nline\nfn main() {\n    run();\n}\nA\tB\na1\tb1\na2\tb2\n---\nend"
    );
    assert_eq!(
        doc("- [x] done\n- [ ] open\n  more").text_as_shown(),
        "[x] done\n[ ] open\n    more"
    );
}

#[test]
fn leaves_are_counted_in_reading_order() {
    // the heading, the paragraph, three items, the quote, the code, six cells, the end
    assert_eq!(doc(MESSAGE).leaves(), 14);
}

#[test]
fn a_selection_keeps_its_part_of_each_block() {
    let doc = doc(MESSAGE);
    // nothing selected: nothing left
    assert!(doc.slice(&[]).blocks.is_empty());
    // inside the paragraph: "ip today" keeps the bold of its part
    let part = doc.slice(&[selected(1, 2..10)]);
    assert_eq!(part.text_as_shown(), "ip today");
    let [Block::Paragraph(spans)] = part.blocks.as_slice() else {
        panic!("{part:?}");
    };
    assert_eq!(spans.len(), 2);
    assert!(!spans[0].style.bold && spans[1].style.bold);
    // an emoji is taken whole when touched
    let emoji = doc.slice(&[selected(1, 11..12)]);
    assert_eq!(emoji.text_as_shown(), "\u{1F389}");
    // across blocks: the end of the second item to the start of the quote
    let across = doc.slice(&[selected(3, 4..5), selected(4, 0..5), selected(5, 0..3)]);
    assert_eq!(across.text_as_shown(), "2. x\n3. three\nquo");
    // words of one line reported apart (a line drawn as words) join
    let words = doc.slice(&[selected(1, 0..5), selected(1, 5..10)]);
    assert_eq!(words.text_as_shown(), "Ship today");
}

#[test]
fn code_and_tables_are_cut_by_lines_and_cells() {
    let doc = doc(MESSAGE);
    // "main() {" and the next line's start
    let code = doc.slice(&[selected(6, 3..18)]);
    assert_eq!(code.text_as_shown(), "main() {\n    ru");
    let [Block::Code(block)] = code.blocks.as_slice() else {
        panic!("{code:?}");
    };
    assert_eq!(block.language.as_deref(), Some("rust"));
    // one cell alone is a paragraph
    let cell = doc.slice(&[selected(10, 0..2)]);
    assert!(matches!(cell.blocks.as_slice(), [Block::Paragraph(_)]));
    assert_eq!(cell.text_as_shown(), "b1");
    // two cells keep the table: the header row and the rows touched
    let cells = doc.slice(&[selected(10, 0..2), selected(11, 0..2)]);
    assert_eq!(cells.text_as_shown(), "\t\n\tb1\na2\t");
    // the rule stays between kept blocks only
    let around = doc.slice(&[selected(12, 0..2), selected(13, 0..3)]);
    assert_eq!(around.text_as_shown(), "b2\n---\nend");
    let after = doc.slice(&[selected(13, 0..3)]);
    assert_eq!(after.text_as_shown(), "end");
}
