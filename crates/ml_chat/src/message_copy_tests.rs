// SPDX-License-Identifier: AGPL-3.0-only

use mm_render::{Context, NoLookup, render};

use super::*;

const TYPED: &str = "* **bold** item in ~town-square";

fn copied(typed: bool) -> Copied {
    let mentions = serde_json::json!({"town-square": {"display_name": "Town Square"}});
    let mut context = Context::new(&NoLookup, "alice");
    context.channel_mentions = mentions.as_object();
    Copied {
        doc: render(TYPED, &context),
        typed: typed.then(|| TYPED.to_owned()),
        team_url: Some("https://chat.example.com/dev".to_owned()),
    }
}

#[test]
fn each_copy_puts_its_format_on_the_clipboard() {
    // ReportedIssues.md CHAT-002 step 2
    let copied = copied(true);
    let settings = CopySettings::default();
    let html = "<ul>\n<li><strong>bold</strong> item in ~town-square</li>\n</ul>";

    let text = copied.clipboard(CopyFormat::Text, settings);
    assert_eq!(text.plain_text, "\u{2022} bold item in ~town-square");
    assert_eq!(text.html, None);

    // Ctrl/Cmd+C: the text, with the HTML beside it for a rich editor
    let rich = copied.clipboard(CopyFormat::TextWithHtml, settings);
    assert_eq!(rich.plain_text, text.plain_text);
    assert_eq!(rich.html.as_deref(), Some(html));

    // Copy HTML: the markup is the text too
    let markup = copied.clipboard(CopyFormat::Html, settings);
    assert_eq!(markup.plain_text, html);
    assert_eq!(markup.html.as_deref(), Some(html));

    let markdown = copied.clipboard(CopyFormat::Markdown, settings);
    assert_eq!(markdown.plain_text, TYPED);
    assert_eq!(markdown.html, None);
}

#[test]
fn the_settings_choose_how_html_and_markdown_are_written() {
    let whole = copied(true);
    // a whole message's Markdown: as typed, or written again
    let rewritten = CopySettings {
        markdown: CopiedMarkdown::Rewritten,
        ..CopySettings::default()
    };
    assert_eq!(whole.markdown(CopySettings::default()), TYPED);
    assert_eq!(whole.markdown(rewritten), "- **bold** item in ~town-square");
    // a selected part has no typed source: always written again
    assert_eq!(
        copied(false).markdown(CopySettings::default()),
        "- **bold** item in ~town-square"
    );

    let links = CopySettings {
        html_links: true,
        ..CopySettings::default()
    };
    assert!(whole.html(links).contains(
        "<a href=\"https://chat.example.com/dev/channels/town-square\">~town-square</a>"
    ));
    assert!(!whole.html(CopySettings::default()).contains("<a "));
    // without a team's address there is nothing to link to
    let teamless = Copied {
        team_url: None,
        ..copied(true)
    };
    assert!(!teamless.html(links).contains("<a "));

    let styled = CopySettings {
        html_style: CopiedHtmlStyle::Styled,
        ..CopySettings::default()
    };
    let quote = Copied {
        doc: render("> quoted", &Context::new(&NoLookup, "alice")),
        typed: None,
        team_url: None,
    };
    assert!(quote.html(styled).starts_with("<blockquote style=\""));
    assert!(
        quote
            .html(CopySettings::default())
            .starts_with("<blockquote>")
    );
}
