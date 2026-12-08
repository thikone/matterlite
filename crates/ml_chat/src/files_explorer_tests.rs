// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;

const DAY: i64 = 86_400_000;
/// 2026-12-09 12:00 UTC, a Wednesday.
const NOW: i64 = 1_796_817_600_000;

fn clock() -> Clock {
    let user: mm_model::User = serde_json::from_value(json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    Clock {
        zone: mm_store::Zone::of(&user),
        military: true,
    }
}

fn file(
    id: &str,
    chat: &str,
    user: &str,
    at: i64,
    dl: DlState,
    text: Option<TextState>,
) -> ExplorerFile {
    ExplorerFile {
        info: FileInfo {
            id: id.into(),
            channel_id: chat.into(),
            user_id: user.into(),
            name: id.into(),
            size: 2048,
            create_at: at,
            mime_type: if id.ends_with(".png") {
                "image/png".into()
            } else {
                String::new()
            },
            ..FileInfo::default()
        },
        dl_state: dl,
        text,
    }
}

fn indexed(id: &str, chat: &str, at: i64) -> ExplorerFile {
    file(id, chat, "bob", at, DlState::Done, Some(TextState::Indexed))
}

struct Fixture {
    me: UserId,
    open: HashSet<ChannelId>,
    listed: HashSet<ChannelId>,
    limits: HashMap<ChannelId, usize>,
    clock: Clock,
}

impl Fixture {
    fn new() -> Self {
        Self {
            me: "me".into(),
            open: HashSet::new(),
            listed: HashSet::new(),
            limits: HashMap::new(),
            clock: clock(),
        }
    }

    fn lines(&self, files: &[ExplorerFile], filter: &Filter) -> Vec<Line> {
        let chat = |id: &ChannelId| (format!("#{id}"), ChannelIcon::Public);
        let user = |id: &UserId| format!("@{id}");
        lines(
            files,
            filter,
            &Context {
                me: &self.me,
                chat: &chat,
                user: &user,
                clock: &self.clock,
                now_ms: NOW,
                open: &self.open,
                listed: &self.listed,
                limits: &self.limits,
            },
        )
    }
}

/// Lines as short strings: `#chat (n)` with `▾` when open, `  name` for files.
fn shape(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| match line {
            Line::Group {
                name,
                count,
                open,
                complete,
                ..
            } => format!(
                "{}{name} ({count}{})",
                if *open { "▾" } else { "▸" },
                if *complete { "" } else { "…" }
            ),
            Line::File(file) => format!("  {}", file.info.name),
            Line::Snippet { text, .. } => format!("    {text}"),
            Line::More { hidden, .. } => format!("  +{hidden}"),
            Line::Note(note) => note.clone(),
        })
        .collect()
}

#[test]
fn chats_are_grouped_newest_first_and_closed_until_opened() {
    let files = [
        indexed("c.txt", "dev", NOW - 10),
        indexed("b.txt", "general", NOW - 20),
        indexed("a.txt", "dev", NOW - 30),
    ];
    let mut fixture = Fixture::new();
    assert_eq!(
        shape(&fixture.lines(&files, &Filter::default())),
        ["▸#dev (2…)", "▸#general (1…)"]
    );
    // A chat whose whole list is known loses the "…".
    fixture.listed.insert("general".into());
    fixture.open.insert("dev".into());
    assert_eq!(
        shape(&fixture.lines(&files, &Filter::default())),
        ["▾#dev (2…)", "  c.txt", "  a.txt", "▸#general (1)"]
    );
    // A long chat shows the first files and how many more.
    fixture.limits.insert("dev".into(), 1);
    assert_eq!(
        shape(&fixture.lines(&files, &Filter::default())),
        ["▾#dev (2…)", "  c.txt", "  +1", "▸#general (1)"]
    );
    assert_eq!(
        shape(&fixture.lines(&[], &Filter::default())),
        ["No files yet. Files sent and received in your chats appear here."]
    );
}

#[test]
fn a_query_opens_matching_chats_and_hides_the_rest() {
    let files = [
        indexed("report.pdf", "dev", NOW - 10),
        indexed("notes.txt", "general", NOW - 20),
        indexed("photo.png", "dev", NOW - 30),
    ];
    let fixture = Fixture::new();
    let names = |name: &str| name.contains("rep");
    let filter = Filter {
        names: Some(&names),
        ..Filter::default()
    };
    assert_eq!(
        shape(&fixture.lines(&files, &filter)),
        ["▾#dev (1…)", "  report.pdf"]
    );
    // Content matches show their snippet under the file; name or content matches.
    let content = HashMap::from([(FileId::from("notes.txt"), "the \u{2}budget\u{3}".to_owned())]);
    let filter = Filter {
        names: Some(&names),
        content: Some(&content),
        ..Filter::default()
    };
    assert_eq!(
        shape(&fixture.lines(&files, &filter)),
        [
            "▾#dev (1…)",
            "  report.pdf",
            "▾#general (1…)",
            "  notes.txt",
            "    the \u{2}budget\u{3}"
        ]
    );
    // Files the server's search found match too, marked so (unless they matched here).
    let server = HashSet::from([FileId::from("photo.png"), FileId::from("report.pdf")]);
    let filter = Filter {
        names: Some(&names),
        server: Some(&server),
        ..Filter::default()
    };
    assert_eq!(
        shape(&fixture.lines(&files, &filter)),
        [
            "▾#dev (2…)",
            "  report.pdf",
            "  photo.png",
            &format!("    {SERVER_MATCH}")
        ]
    );
    let nothing = |_: &str| false;
    let filter = Filter {
        names: Some(&nothing),
        ..Filter::default()
    };
    assert_eq!(shape(&fixture.lines(&files, &filter)), ["No files match."]);
}

#[test]
fn types_and_the_active_chat_filter() {
    let files = [
        indexed("report.pdf", "dev", NOW - 10),
        indexed("photo.png", "dev", NOW - 20),
        indexed("main.rs", "general", NOW - 30),
    ];
    let fixture = Fixture::new();
    let filter = Filter {
        types: TypeFilter::Documents,
        ..Filter::default()
    };
    assert_eq!(shape(&fixture.lines(&files, &filter)), ["▸#dev (1…)"]);
    let dev = ChannelId::from("dev");
    let filter = Filter {
        chat: Some(&dev),
        ..Filter::default()
    };
    assert_eq!(
        shape(&fixture.lines(&files, &filter)),
        ["▾#dev (2…)", "  report.pdf", "  photo.png"]
    );
    assert!(TypeFilter::Text.matches(&files[2].info));
    assert!(TypeFilter::Images.matches(&files[1].info));
}

#[test]
fn rows_say_who_sent_what_when_and_why_content_is_missing() {
    let fixture = {
        let mut fixture = Fixture::new();
        fixture.open.insert("dev".into());
        fixture
    };
    let files = [
        file(
            "mine.txt",
            "dev",
            "me",
            NOW - 3_600_000,
            DlState::Done,
            None,
        ),
        file(
            "old.zip",
            "dev",
            "bob",
            NOW - 3 * DAY,
            DlState::SkippedSize,
            None,
        ),
        file(
            "older.bin",
            "dev",
            "bob",
            NOW - 40 * DAY,
            DlState::Done,
            Some(TextState::Unsupported),
        ),
        file(
            "ancient.png",
            "dev",
            "bob",
            NOW - 400 * DAY,
            DlState::Done,
            Some(TextState::Unsupported),
        ),
    ];
    let lines = fixture.lines(&files, &Filter::default());
    let rows: Vec<_> = lines
        .iter()
        .filter_map(|line| match line {
            Line::File(file) => Some((
                file.sent,
                file.sender.clone(),
                file.when.clone(),
                file.badge,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                true,
                "you".to_owned(),
                "11:00".to_owned(),
                Some(Badge::Indexing)
            ),
            (
                false,
                "@bob".to_owned(),
                "Sun".to_owned(),
                Some(Badge::OverLimit)
            ),
            (
                false,
                "@bob".to_owned(),
                "30 Oct".to_owned(),
                Some(Badge::NoText)
            ),
            // Images have no text: no badge for that.
            (false, "@bob".to_owned(), "4 Nov 2025".to_owned(), None),
        ]
    );
    let badges = [
        (DlState::Pending, None, Some(Badge::Queued)),
        (DlState::Failed, None, Some(Badge::Retrying)),
        (DlState::SkippedPolicy, None, Some(Badge::NotDownloaded)),
        (DlState::Denied, None, Some(Badge::Denied)),
        (
            DlState::Evicted,
            Some(TextState::Indexed),
            Some(Badge::Evicted),
        ),
        (
            DlState::Done,
            Some(TextState::TooLarge),
            Some(Badge::TooLarge),
        ),
        (DlState::Done, Some(TextState::Indexed), None),
    ];
    for (dl, text, expected) in badges {
        assert_eq!(
            badge(&file("x.txt", "dev", "bob", 0, dl, text)),
            expected,
            "{dl:?} {text:?}"
        );
    }
}

#[test]
fn remaining_files_and_the_coverage_line() {
    let files = [
        file("a", "dev", "bob", 3, DlState::Pending, None),
        file("b", "dev", "bob", 2, DlState::SkippedSize, None),
        file("c", "general", "bob", 1, DlState::Evicted, None),
        file(
            "d",
            "dev",
            "bob",
            0,
            DlState::Evicted,
            Some(TextState::Indexed),
        ),
        file("e", "dev", "bob", 0, DlState::Denied, None),
    ];
    let ids = |list: Vec<FileInfo>| {
        list.into_iter()
            .map(|info| info.id.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(remaining(&files, None)), ["a", "b", "c"]);
    assert_eq!(ids(remaining(&files, Some(&"dev".into()))), ["a", "b"]);

    let coverage = TextCoverage {
        indexed: 1208,
        not_downloaded: 14,
        over_size: 3,
        denied: 2,
        unsupported: 7,
        failed: 2,
        ..TextCoverage::default()
    };
    assert_eq!(
        coverage_lines(&coverage, Some(3), 0),
        (
            "3 matches in 1,208 files searched".to_owned(),
            "14 not downloaded yet · 3 over the size limit · 2 access denied · 9 without text"
                .to_owned()
        )
    );
    assert_eq!(
        coverage_lines(&coverage, None, 5 * 1024 * 1024).0,
        "1,236 files · 1,208 indexed · 5.0 MB on disk"
    );
    assert!(has_remaining(&coverage));
    assert!(!has_remaining(&TextCoverage::default()));
    assert_eq!(thousands(1_234_567), "1,234,567");
    assert_eq!(thousands(12), "12");
}
