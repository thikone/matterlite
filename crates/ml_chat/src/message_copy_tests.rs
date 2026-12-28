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

fn saved() -> SavedMessage {
    SavedMessage {
        copied: copied(true),
        author: "Alice [QA]".to_owned(),
        chat: "Dev: Q/A".to_owned(),
        posted: chrono::NaiveDate::from_ymd_opt(2026, 12, 27)
            .unwrap()
            .and_hms_opt(9, 5, 0)
            .unwrap(),
        time: "9:05 AM".to_owned(),
    }
}

#[test]
fn the_save_dialog_suggests_the_chat_and_the_time() {
    // ReportedIssues.md CHAT-002 step 3 (user decision): sorts by chat and time
    let saved = saved();
    assert_eq!(saved.title(), "Dev: Q/A 2026-12-27 0905");
    // what a file name can't have is replaced
    assert_eq!(saved.file_name(), "Dev_ Q_A 2026-12-27 0905.txt");
    let types = SaveFormat::file_types();
    let names: Vec<(&str, &str)> = types
        .iter()
        .map(|file_type| (file_type.name.as_str(), file_type.extensions[0].as_str()))
        .collect();
    assert_eq!(
        names,
        [("Text", "txt"), ("HTML", "html"), ("Markdown", "md")]
    );
}

#[test]
fn the_files_extension_names_the_format() {
    for (name, format) in [
        ("a.txt", SaveFormat::Text),
        ("a.html", SaveFormat::Html),
        ("a.HTM", SaveFormat::Html),
        ("a.md", SaveFormat::Markdown),
        ("a.Markdown", SaveFormat::Markdown),
        // any other, or none: text
        ("a.log", SaveFormat::Text),
        ("a", SaveFormat::Text),
        ("html", SaveFormat::Text),
    ] {
        assert_eq!(SaveFormat::of(Path::new(name)), format, "{name}");
    }
}

#[test]
fn a_saved_message_is_under_its_author_and_time() {
    // user decision: a first line naming the author and when the message was posted
    let saved = saved();
    let settings = CopySettings::default();
    assert_eq!(
        saved.contents(SaveFormat::Text, settings),
        "Alice [QA] 2026-12-27 9:05 AM\n\u{2022} bold item in ~town-square\n"
    );
    assert_eq!(
        saved.contents(SaveFormat::Markdown, settings),
        format!("**Alice \\[QA\\]** 2026-12-27 9:05 AM\n\n{TYPED}\n")
    );
    assert_eq!(
        saved.contents(SaveFormat::Html, settings),
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Dev: Q/A 2026-12-27 0905</title>\n</head>\n<body>\n\
         <p><strong>Alice [QA]</strong> 2026-12-27 9:05 AM</p>\n\
         <ul>\n<li><strong>bold</strong> item in ~town-square</li>\n</ul>\n\
         </body>\n</html>\n"
    );
}
