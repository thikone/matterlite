// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::{ChannelId, UserId};

use super::*;
use crate::{ChannelInfo, Context, Lookup, UserInfo, render};

struct Known;

impl Lookup for Known {
    fn user(&self, username: &str) -> Option<UserInfo> {
        (username == "bob").then(|| UserInfo {
            id: UserId::new("bob-id"),
            display_name: "Bob B".to_owned(),
        })
    }

    fn channel(&self, name: &str) -> Option<ChannelInfo> {
        (name == "town-square").then(|| ChannelInfo {
            id: ChannelId::new("town-id"),
            display_name: "Town Square".to_owned(),
        })
    }

    fn custom_emoji(&self, name: &str) -> bool {
        name == "partyparrot"
    }
}

fn doc(message: &str) -> MessageDoc {
    let mut context = Context::new(&Known, "alice");
    context.inline_latex = true;
    context.latex = true;
    render(message, &context)
}

fn html(message: &str) -> String {
    doc(message).to_html(&HtmlOptions::default())
}

/// A paragraph of one plain text.
fn text(text: &str) -> MessageDoc {
    MessageDoc {
        blocks: vec![Block::Paragraph(vec![Span::text(text, Style::default())])],
        jumbo_emoji: false,
    }
}

const MESSAGE: &str = "# Plan\n\nShip **today** :tada: :partyparrot:\n\n1. one\n2. two `x`\n3. three\n\n> quoted\n> line\n\n```rust\nfn main() {\n    run();\n}\n```\n\n| A | B |\n|---|:-:|\n| a1 | b1 |\n| a2 | b2 |\n\n---\n\nend";

#[test]
fn a_message_is_written_as_html() {
    // ReportedIssues.md CHAT-002: Copy HTML
    assert_eq!(
        html(MESSAGE),
        "<h1>Plan</h1>\n\
         <p>Ship <strong>today</strong> \u{1F389} :partyparrot:</p>\n\
         <ol>\n<li>one</li>\n<li>two <code>x</code></li>\n<li>three</li>\n</ol>\n\
         <blockquote>\n<p>quoted<br>\nline</p>\n</blockquote>\n\
         <pre><code class=\"language-rust\">fn main() {\n    run();\n}</code></pre>\n\
         <table>\n<thead>\n<tr><th>A</th><th align=\"center\">B</th></tr>\n</thead>\n\
         <tbody>\n<tr><td>a1</td><td align=\"center\">b1</td></tr>\n\
         <tr><td>a2</td><td align=\"center\">b2</td></tr>\n</tbody>\n</table>\n\
         <hr>\n\
         <p>end</p>"
    );
}

#[test]
fn html_keeps_marks_links_and_lists() {
    // one tag around the spans sharing a mark, a link's spans in one link
    assert_eq!(
        html("**bold @bob _both_** ~~gone~~"),
        "<p><strong>bold @bob <em>both</em></strong> <del>gone</del></p>"
    );
    assert_eq!(
        html("[a **b** c](https://example.com/?q=1&r=\"2\") and https://example.com"),
        "<p><a href=\"https://example.com/?q=1&amp;r=&quot;2&quot;\">a <strong>b</strong> c</a> and \
         <a href=\"https://example.com\">https://example.com</a></p>"
    );
    assert_eq!(html("1 < 2 & 3 > 2"), "<p>1 &lt; 2 &amp; 3 &gt; 2</p>");
    assert_eq!(
        html("3. three\n4. four\n\n- [x] done\n- [ ] open\n  - inner"),
        "<ol start=\"3\">\n<li>three</li>\n<li>four</li>\n</ol>\n\
         <ul>\n<li><input type=\"checkbox\" disabled checked> done</li>\n\
         <li><input type=\"checkbox\" disabled> open\n<ul>\n<li>inner</li>\n</ul></li>\n</ul>"
    );
    // a loose list keeps its paragraphs
    assert_eq!(
        html("- one\n\n  more\n- two"),
        "<ul>\n<li><p>one</p>\n<p>more</p></li>\n<li><p>two</p></li>\n</ul>"
    );
    assert_eq!(
        html("![logo](https://example.com/logo.png =40x20) $x^2$\n\n```latex\n\\frac{1}{2}\n```"),
        "<p><img src=\"https://example.com/logo.png\" alt=\"logo\" width=\"40\" height=\"20\"> \
         $x^2$</p>\n<pre><code class=\"language-latex\">\\frac{1}{2}</code></pre>"
    );
}

#[test]
fn html_links_channels_and_people_when_asked() {
    let message = "@bob and @nobody in ~town-square, @all #tag";
    // as their text: nothing needs the server
    assert_eq!(
        html(message),
        "<p>@bob and @nobody in ~town-square, @all #tag</p>"
    );
    let options = HtmlOptions {
        styled: false,
        links: Some(Links {
            team_url: "https://chat.example.com/dev".to_owned(),
        }),
    };
    assert_eq!(
        doc(message).to_html(&options),
        "<p><a href=\"https://chat.example.com/dev/messages/@bob\">@bob</a> and @nobody in \
         <a href=\"https://chat.example.com/dev/channels/town-square\">~town-square</a>, @all \
         #tag</p>"
    );
    // a channel of another team, as the post's `channel_mentions` names it
    let mentions = serde_json::json!({"ops": {"display_name": "Ops", "team_name": "infra"}});
    let mut context = Context::new(&Known, "alice");
    context.channel_mentions = mentions.as_object();
    assert_eq!(
        render("~ops", &context).to_html(&options),
        "<p><a href=\"https://chat.example.com/infra/channels/ops\">~ops</a></p>"
    );
}

#[test]
fn styled_html_brings_borders_and_code_colours() {
    let options = HtmlOptions {
        styled: true,
        links: None,
    };
    let styled = doc("> q\n\n`x`\n\n```\ny\n```\n\n| A |\n|--:|\n| a |").to_html(&options);
    assert_eq!(
        styled,
        "<blockquote style=\"margin-left:0;padding-left:12px;border-left:3px solid #c8c8c8\">\n\
         <p>q</p>\n</blockquote>\n\
         <p><code style=\"background:#f4f4f4;color:#1f1f1f;padding:0 3px;\
         font-family:Consolas,Menlo,monospace\">x</code></p>\n\
         <pre style=\"background:#f4f4f4;color:#1f1f1f;padding:8px;\
         font-family:Consolas,Menlo,monospace\"><code>y</code></pre>\n\
         <table style=\"border-collapse:collapse\">\n<thead>\n\
         <tr><th style=\"border:1px solid #c8c8c8;padding:4px 8px;text-align:right\">A</th></tr>\n\
         </thead>\n<tbody>\n\
         <tr><td style=\"border:1px solid #c8c8c8;padding:4px 8px;text-align:right\">a</td></tr>\n\
         </tbody>\n</table>"
    );
}

#[test]
fn a_page_wraps_a_fragment_for_a_file() {
    // ReportedIssues.md CHAT-002 step 3: a saved .html file is a whole page
    assert_eq!(
        html_page("Q&A <1>", "<p>hi</p>"),
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Q&amp;A &lt;1&gt;</title>\n</head>\n<body>\n<p>hi</p>\n</body>\n</html>\n"
    );
}

#[test]
fn a_message_is_written_as_markdown() {
    // ReportedIssues.md CHAT-002: Copy Markdown of a selection
    assert_eq!(
        doc(MESSAGE).to_markdown(),
        "# Plan\n\nShip **today** :tada: :partyparrot:\n\n1. one\n2. two `x`\n3. three\n\n\
         > quoted\n> line\n\n```rust\nfn main() {\n    run();\n}\n```\n\n\
         | A | B |\n| --- | :-: |\n| a1 | b1 |\n| a2 | b2 |\n\n---\n\nend"
    );
    assert_eq!(
        doc("* a\n* b\n    1. c\n\n- [x] done\n\n+ one\n\n  more\n+ two").to_markdown(),
        "- a\n- b\n  1. c\n\n- [x] done\n\n- one\n\n  more\n\n- two"
    );
    // marks stay beside what they mark
    let spans = vec![
        Span::text(
            "bold ",
            Style {
                bold: true,
                ..Style::default()
            },
        ),
        Span::text("plain", Style::default()),
    ];
    let cut = MessageDoc {
        blocks: vec![Block::Paragraph(spans)],
        jumbo_emoji: false,
    };
    assert_eq!(cut.to_markdown(), "**bold** plain");
}

#[test]
fn markdown_reads_back_as_the_same_document() {
    for message in [
        MESSAGE,
        "**bold @bob _both_** ~~gone~~ *it* and ***all***",
        "*a***b** and **c***d* and ***e****f*",
        "[a **b** c](https://example.com/a_b) and https://example.com/x_y_z and www.example.com",
        "[spaced](<https://example.com/a b>) [`code`](https://example.com)",
        "`` a`b `` and ``` `` ``` and `plain`",
        "@bob in ~town-square with #hashtag :tada: :partyparrot: \u{1F389} $x^2$",
        "![logo](https://example.com/logo.png =40x20) ![](https://example.com/i.png)",
        "line one\nline two\n\nnext",
        "> quote\n>\n> - item\n>   more\n\nafter",
        "1. one\n   - inner\n   - other\n2. two\n\n   para",
        "- [ ] open\n- [x] done",
        "````md\n```\ninner\n```\n````\n\n```latex\n\\frac{1}{2}\n```",
        "| A | B |\n|:--|--:|\n| a \\| x | `b\\|c` |\n| **d** | [e](https://example.com) |",
        "## Heading with *style*\n\n---\n\ntext",
    ] {
        let first = doc(message);
        let written = first.to_markdown();
        assert_eq!(doc(&written), first, "{message:?} written as {written:?}");
    }
}

#[test]
fn text_that_reads_as_markdown_is_escaped() {
    for shown in [
        "*not* _marked_ **at** `all`",
        "snake_case and 2 * 3 * 4 stay",
        "# not a heading",
        "#1 is fine",
        "> not a quote",
        "- not an item",
        "+ nor this",
        "1. not numbered",
        "2) nor this",
        "---",
        "===",
        "a [link](https://example.com) written out",
        "a <b>tag</b> and <https://example.com> and a < b",
        "~not struck~ and ~~neither~~",
        "one ~ only",
        "AT&T &amp; &#38; co",
        "C:\\Users\\me and a \\* star",
        "first\n# second\n- third\n1. fourth",
        "a | b\n--- | ---\nc | d",
        "ends with a backslash\\",
        // a raw HTML block is shown as its text
        "<div>\nraw\n</div>",
    ] {
        let mut spans = Vec::new();
        for (index, line) in shown.split('\n').enumerate() {
            if index > 0 {
                spans.push(Span {
                    text: "\n".to_owned(),
                    style: Style::default(),
                    kind: SpanKind::LineBreak,
                });
            }
            spans.push(Span::text(line, Style::default()));
        }
        let first = MessageDoc {
            blocks: vec![Block::Paragraph(spans)],
            jumbo_emoji: false,
        };
        let written = first.to_markdown();
        assert_eq!(
            doc(&written).text_as_shown(),
            shown,
            "{shown:?} written as {written:?}"
        );
        assert_eq!(doc(&written).blocks.len(), 1, "{written:?}");
    }
    // what needs no escape gets none
    assert_eq!(
        text("snake_case, 2 * 3, #1, a < b, C:\\Users, one ~ only, AT&T").to_markdown(),
        "snake_case, 2 * 3, #1, a < b, C:\\Users, one ~ only, AT&T"
    );
}
