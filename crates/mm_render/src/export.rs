// SPDX-License-Identifier: AGPL-3.0-only

//! A message's document written as HTML and as Markdown (ReportedIssues.md CHAT-002), for a
//! whole message or the part a selection covers ([`MessageDoc::slice`]).
//!
//! Both walk a run of spans as [`Event`]s, so bold, italic and struck text open and close
//! once around the spans that share them, and a link's spans stay in one link.

use crate::doc::{Alignment, Block, ListItem, MessageDoc, Span, SpanKind, Style, Table};

/// How the HTML is written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HtmlOptions {
    /// A few inline styles: borders on tables, a bar beside quotes, a background behind code.
    pub styled: bool,
    /// Channels and people as links to the server; `None` writes them as their text.
    pub links: Option<Links>,
}

/// Where the links of channels and people go, as the webapp's addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Links {
    /// `{site}/{team name}` of the message's team, without a trailing `/`.
    pub team_url: String,
}

impl Links {
    /// `{site}` of [`Self::team_url`], for a channel of another team.
    fn site(&self) -> &str {
        self.team_url
            .rsplit_once('/')
            .map_or(self.team_url.as_str(), |(site, _)| site)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Bold,
    Italic,
    Strike,
}

const MARKS: [Mark; 3] = [Mark::Bold, Mark::Italic, Mark::Strike];

fn has(style: Style, mark: Mark) -> bool {
    match mark {
        Mark::Bold => style.bold,
        Mark::Italic => style.italic,
        Mark::Strike => style.strike,
    }
}

/// A run of spans in writing order.
#[derive(Debug)]
enum Event<'a> {
    Open(Mark),
    Close(Mark),
    Span(&'a Span),
    /// A link to this address opens; its spans follow.
    LinkStart(&'a str),
    LinkEnd(&'a str),
    /// A link shown as its own address (`https://…`, `www.…`, `a@b.c`), which Markdown links
    /// without markup.
    Address(&'a Span),
}

/// Whether a link's span shows the address it goes to.
fn is_address(span: &Span) -> bool {
    match &span.kind {
        SpanKind::Link(url) => {
            !span.style.code
                && (*url == span.text
                    || url.strip_prefix("http://") == Some(span.text.as_str())
                    || url.strip_prefix("mailto:") == Some(span.text.as_str()))
        }
        _ => false,
    }
}

/// The spans as events: a mark opens before the first span that has it and closes after the
/// last, blank spans staying outside it (Markdown's marks can't open or close beside a space).
/// `outer` marks are open around the run already; `in_link` runs are a link's own spans.
fn events<'a>(spans: &'a [Span], outer: &[Mark], in_link: bool, out: &mut Vec<Event<'a>>) {
    let mut open: Vec<Mark> = Vec::new();
    // the blank spans written last: a mark closes before them
    let mut blanks = 0;
    let mut index = 0;
    while index < spans.len() {
        let span = &spans[index];
        // a link's spans go together
        let link = match &span.kind {
            SpanKind::Link(url) if !in_link => Some(url.as_str()),
            _ => None,
        };
        let length = match link {
            Some(url) => spans[index..]
                .iter()
                .take_while(|next| matches!(&next.kind, SpanKind::Link(other) if other == url))
                .count(),
            None => 1,
        };
        let group = &spans[index..index + length];
        index += length;
        if link.is_none() && span.shown().chars().all(char::is_whitespace) {
            out.push(Event::Span(span));
            blanks += 1;
            continue;
        }
        let wanted: Vec<Mark> = MARKS
            .into_iter()
            .filter(|mark| !outer.contains(mark) && group.iter().all(|span| has(span.style, *mark)))
            .collect();
        // marks close in the order they opened, so one the group keeps may close and open again
        while open.iter().any(|mark| !wanted.contains(mark)) {
            if let Some(mark) = open.pop() {
                out.insert(out.len() - blanks, Event::Close(mark));
            }
        }
        blanks = 0;
        for mark in &wanted {
            if !open.contains(mark) {
                open.push(*mark);
                out.push(Event::Open(*mark));
            }
        }
        match link {
            Some(_) if length == 1 && is_address(span) => out.push(Event::Address(span)),
            Some(url) => {
                out.push(Event::LinkStart(url));
                let around: Vec<Mark> = outer.iter().chain(&wanted).copied().collect();
                events(group, &around, true, out);
                out.push(Event::LinkEnd(url));
            }
            None => out.push(Event::Span(span)),
        }
    }
    while let Some(mark) = open.pop() {
        out.insert(out.len() - blanks, Event::Close(mark));
    }
}

/// Whether a list is written tight: every item is one paragraph at most, then lists only.
fn is_tight(items: &[ListItem]) -> bool {
    items.iter().all(|item| {
        let lists = match item.blocks.first() {
            Some(Block::Paragraph(_)) => &item.blocks[1..],
            _ => &item.blocks[..],
        };
        lists
            .iter()
            .all(|block| matches!(block, Block::List { .. }))
    })
}

// ---- HTML ----

const TABLE_STYLE: &str = "border-collapse:collapse";
const CELL_STYLE: &str = "border:1px solid #c8c8c8;padding:4px 8px";
const QUOTE_STYLE: &str = "margin-left:0;padding-left:12px;border-left:3px solid #c8c8c8";
const CODE_FONT: &str = "font-family:Consolas,Menlo,monospace";
const CODE_COLORS: &str = "background:#f4f4f4;color:#1f1f1f";

/// `text` with the characters HTML reads as markup written as entities.
fn escape_html(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(character),
        }
    }
}

/// A whole HTML page around a fragment, for a file: its character set named, so a browser
/// reads it right, and a title.
pub fn html_page(title: &str, body: &str) -> String {
    let mut escaped = String::new();
    escape_html(title, &mut escaped);
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{escaped}</title>\n\
         </head>\n<body>\n{body}\n</body>\n</html>\n"
    )
}

struct Html<'a> {
    options: &'a HtmlOptions,
    out: String,
}

impl Html<'_> {
    /// An opening tag with its attributes (name and value; the value is escaped).
    fn tag(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.out.push('<');
        self.out.push_str(name);
        for (attribute, value) in attributes {
            self.out.push(' ');
            self.out.push_str(attribute);
            if !value.is_empty() {
                self.out.push_str("=\"");
                escape_html(value, &mut self.out);
                self.out.push('"');
            }
        }
        self.out.push('>');
    }

    /// An opening tag, with `style` when the HTML is styled.
    fn styled_tag(&mut self, name: &str, style: &str) {
        if self.options.styled {
            self.tag(name, &[("style", style)]);
        } else {
            self.tag(name, &[]);
        }
    }

    fn close(&mut self, name: &str) {
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
    }

    fn text(&mut self, text: &str) {
        escape_html(text, &mut self.out);
    }

    /// Text with its lines broken as they are shown (a raw HTML block is one text of lines).
    fn lines(&mut self, text: &str) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.out.push_str("<br>\n");
            }
            self.text(line);
        }
    }

    fn spans(&mut self, spans: &[Span]) {
        let mut run = Vec::new();
        events(spans, &[], false, &mut run);
        let name = |mark: &Mark| match mark {
            Mark::Bold => "strong",
            Mark::Italic => "em",
            Mark::Strike => "del",
        };
        for event in run {
            match event {
                Event::Open(mark) => self.tag(name(&mark), &[]),
                Event::Close(mark) => self.close(name(&mark)),
                Event::LinkStart(url) => self.tag("a", &[("href", url)]),
                Event::LinkEnd(_) => self.close("a"),
                Event::Address(span) => {
                    let url = match &span.kind {
                        SpanKind::Link(url) => Some(url.clone()),
                        _ => None,
                    };
                    self.linked(url, &span.text);
                }
                Event::Span(span) => self.span(span),
            }
        }
    }

    fn span(&mut self, span: &Span) {
        match &span.kind {
            SpanKind::LineBreak => self.out.push_str("<br>\n"),
            SpanKind::Image { url, width, height } => {
                let (width, height) = (
                    width.map(|width| width.to_string()),
                    height.map(|height| height.to_string()),
                );
                let mut attributes = vec![("src", url.as_str()), ("alt", span.text.as_str())];
                if let Some(width) = &width {
                    attributes.push(("width", width));
                }
                if let Some(height) = &height {
                    attributes.push(("height", height));
                }
                self.tag("img", &attributes);
            }
            SpanKind::Math => {
                self.text("$");
                self.text(&span.text);
                self.text("$");
            }
            SpanKind::Mention(mention) => {
                // a person has a direct chat; `@channel`, `@all` and `@here` have no address
                let url = self
                    .options
                    .links
                    .as_ref()
                    .filter(|_| !mention.special && mention.user.is_some())
                    .map(|links| format!("{}/messages/@{}", links.team_url, mention.username));
                self.linked(url, &span.text);
            }
            SpanKind::Channel(channel) => {
                let url = self
                    .options
                    .links
                    .as_ref()
                    .map(|links| match &channel.team {
                        Some(team) => format!("{}/{team}/channels/{}", links.site(), channel.name),
                        None => format!("{}/channels/{}", links.team_url, channel.name),
                    });
                self.linked(url, &span.text);
            }
            SpanKind::Text | SpanKind::Link(_) if span.style.code => {
                if self.options.styled {
                    let style = format!("{CODE_COLORS};padding:0 3px;{CODE_FONT}");
                    self.tag("code", &[("style", &style)]);
                } else {
                    self.tag("code", &[]);
                }
                self.text(&span.text);
                self.close("code");
            }
            SpanKind::Text | SpanKind::Link(_) | SpanKind::Hashtag | SpanKind::Emoji(_) => {
                self.lines(&span.shown())
            }
        }
    }

    /// `text`, in a link when it has an address.
    fn linked(&mut self, url: Option<String>, text: &str) {
        match url {
            Some(url) => {
                self.tag("a", &[("href", &url)]);
                self.lines(text);
                self.close("a");
            }
            None => self.lines(text),
        }
    }

    /// The blocks, each on lines of its own; a `tight` list item's paragraph without its tag.
    fn blocks(&mut self, blocks: &[Block], tight: bool) {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                self.out.push('\n');
            }
            match block {
                Block::Paragraph(spans) if tight => self.spans(spans),
                Block::Paragraph(spans) => {
                    self.tag("p", &[]);
                    self.spans(spans);
                    self.close("p");
                }
                Block::Heading { level, spans } => {
                    let name = format!("h{}", (*level).clamp(1, 6));
                    self.tag(&name, &[]);
                    self.spans(spans);
                    self.close(&name);
                }
                Block::Quote(blocks) => {
                    self.styled_tag("blockquote", QUOTE_STYLE);
                    self.out.push('\n');
                    self.blocks(blocks, false);
                    self.out.push('\n');
                    self.close("blockquote");
                }
                Block::List { start, items } => self.list(*start, items),
                Block::Code(code) => self.code(code.language.as_deref(), &code.shown()),
                Block::Math(tex) => self.code(Some("latex"), tex),
                Block::Table(table) => self.table(table),
                Block::Rule => self.tag("hr", &[]),
            }
        }
    }

    fn list(&mut self, start: Option<usize>, items: &[ListItem]) {
        let name = if start.is_some() { "ol" } else { "ul" };
        match start {
            Some(start) if start != 1 => self.tag(name, &[("start", &start.to_string())]),
            _ => self.tag(name, &[]),
        }
        let tight = is_tight(items);
        for item in items {
            self.out.push('\n');
            self.tag("li", &[]);
            if let Some(done) = item.task {
                // as GitHub's Markdown writes a task
                let mut attributes = vec![("type", "checkbox"), ("disabled", "")];
                if done {
                    attributes.push(("checked", ""));
                }
                self.tag("input", &attributes);
                self.out.push(' ');
            }
            self.blocks(&item.blocks, tight);
            self.close("li");
        }
        self.out.push('\n');
        self.close(name);
    }

    fn code(&mut self, language: Option<&str>, code: &str) {
        let style = format!("{CODE_COLORS};padding:8px;{CODE_FONT}");
        self.styled_tag("pre", &style);
        match language {
            Some(language) => self.tag("code", &[("class", &format!("language-{language}"))]),
            None => self.tag("code", &[]),
        }
        self.text(code);
        self.close("code");
        self.close("pre");
    }

    fn table(&mut self, table: &Table) {
        self.styled_tag("table", TABLE_STYLE);
        self.out.push_str("\n<thead>\n");
        self.row("th", &table.header, &table.alignments);
        self.out.push_str("\n</thead>\n<tbody>");
        for row in &table.rows {
            self.out.push('\n');
            self.row("td", row, &table.alignments);
        }
        self.out.push_str("\n</tbody>\n");
        self.close("table");
    }

    fn row(&mut self, name: &str, cells: &[Vec<Span>], alignments: &[Alignment]) {
        self.tag("tr", &[]);
        for (index, cell) in cells.iter().enumerate() {
            let align = match alignments.get(index) {
                Some(Alignment::Left) => Some("left"),
                Some(Alignment::Center) => Some("center"),
                Some(Alignment::Right) => Some("right"),
                Some(Alignment::None) | None => None,
            };
            match (self.options.styled, align) {
                (true, Some(align)) => {
                    let style = format!("{CELL_STYLE};text-align:{align}");
                    self.tag(name, &[("style", &style)]);
                }
                (true, None) => self.tag(name, &[("style", CELL_STYLE)]),
                (false, Some(align)) => self.tag(name, &[("align", align)]),
                (false, None) => self.tag(name, &[]),
            }
            self.spans(cell);
            self.close(name);
        }
        self.close("tr");
    }
}

// ---- Markdown ----

/// Where a run of spans is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A paragraph: its lines can start like a block and are escaped then.
    Paragraph,
    /// A heading: one line.
    Heading,
    /// A table cell: one line, `|` escaped.
    Cell,
}

/// A run of spans being written as Markdown.
struct Inline {
    place: Place,
    out: String,
    /// Marks opened and not written yet: they go behind the blank start of what follows.
    pending: String,
    /// The run's plain text has more than one `~`, which could strike what is between them.
    tildes: bool,
}

impl Inline {
    fn write(spans: &[Span], place: Place) -> String {
        let tildes = spans
            .iter()
            .filter(|span| matches!(span.kind, SpanKind::Text | SpanKind::Link(_)))
            .filter(|span| !span.style.code)
            .map(|span| span.text.matches('~').count())
            .sum::<usize>()
            > 1;
        let mut inline = Self {
            place,
            out: String::new(),
            pending: String::new(),
            tildes,
        };
        let mut run = Vec::new();
        events(spans, &[], false, &mut run);
        let delimiter = |mark: &Mark| match mark {
            Mark::Bold => "**",
            Mark::Italic => "*",
            Mark::Strike => "~~",
        };
        for event in run {
            match event {
                Event::Open(mark) => inline.pending.push_str(delimiter(&mark)),
                Event::Close(mark) => inline.before_blank_end(delimiter(&mark)),
                Event::LinkStart(_) => {
                    inline.flush();
                    inline.out.push('[');
                }
                Event::LinkEnd(url) => inline.before_blank_end(&format!("]({})", link_target(url))),
                Event::Address(span) => {
                    inline.flush();
                    inline.out.push_str(&span.text);
                }
                Event::Span(span) => inline.span(span),
            }
        }
        inline.out
    }

    /// Writes `text` before the blank end of what is written: a closing mark has to follow
    /// what it closes at once.
    fn before_blank_end(&mut self, text: &str) {
        let end = self.out.trim_end().len();
        self.out.insert_str(end, text);
    }

    /// Writes the marks waiting to open.
    fn flush(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        self.out.push_str(&pending);
    }

    /// Whether the line being written has nothing but blanks yet.
    fn at_line_start(&self) -> bool {
        self.place == Place::Paragraph
            && self
                .out
                .rsplit('\n')
                .next()
                .is_none_or(|line| line.trim().is_empty())
    }

    /// A line break: a line's end in a paragraph, a space where there is one line only.
    fn line_break(&mut self) {
        match self.place {
            Place::Paragraph => self.out.push('\n'),
            Place::Heading | Place::Cell => self.out.push(' '),
        }
    }

    fn span(&mut self, span: &Span) {
        match &span.kind {
            SpanKind::LineBreak => self.line_break(),
            SpanKind::Text | SpanKind::Link(_) if span.style.code => {
                self.flush();
                let code = code_span(&span.text);
                match self.place {
                    Place::Cell => self.out.push_str(&code.replace('|', "\\|")),
                    _ => self.out.push_str(&code),
                }
            }
            SpanKind::Text | SpanKind::Link(_) => self.text(&span.text),
            // as they were typed: `@name`, `~channel`, `#tag`, `:emoji:` or the character
            SpanKind::Mention(_)
            | SpanKind::Channel(_)
            | SpanKind::Hashtag
            | SpanKind::Emoji(_) => {
                self.flush();
                self.out.push_str(&span.text);
            }
            SpanKind::Image { url, width, height } => {
                self.flush();
                self.out.push_str("![");
                self.escaped(&span.text, false);
                self.out.push_str("](");
                self.out.push_str(&link_target(url));
                if width.is_some() || height.is_some() {
                    let size = |size: &Option<u32>| size.map(|size| size.to_string());
                    self.out.push_str(" =");
                    self.out.push_str(&size(width).unwrap_or_default());
                    if let Some(height) = size(height) {
                        self.out.push('x');
                        self.out.push_str(&height);
                    }
                }
                self.out.push(')');
            }
            SpanKind::Math => {
                self.flush();
                self.out.push('$');
                self.out.push_str(&span.text);
                self.out.push('$');
            }
        }
    }

    /// Plain text, line by line (a raw HTML block is one text with its lines).
    fn text(&mut self, text: &str) {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                self.line_break();
            }
            // the marks waiting to open go behind the line's blank start
            let start = line.len() - line.trim_start().len();
            self.out.push_str(&line[..start]);
            if start < line.len() {
                let line_start = self.pending.is_empty() && self.at_line_start();
                self.flush();
                self.escaped(&line[start..], line_start);
            }
        }
    }

    /// `text` (no line breaks, no blank start) with what Markdown would read as markup
    /// escaped; `line_start`: it starts a paragraph's line, which must not turn into a block.
    fn escaped(&mut self, text: &str, line_start: bool) {
        let characters: Vec<char> = text.chars().collect();
        let mut index = 0;
        if line_start {
            index = self.block_start(&characters);
        }
        while index < characters.len() {
            let character = characters[index];
            let before = index.checked_sub(1).map(|index| characters[index]);
            let after = characters.get(index + 1).copied();
            let escape = match character {
                // a backslash is one only before punctuation and at a line's end
                '\\' => after.is_none_or(|after| after.is_ascii_punctuation()),
                '`' | '[' | ']' => true,
                // between blanks it marks nothing
                '*' => {
                    !(before.is_some_and(char::is_whitespace)
                        && after.is_some_and(char::is_whitespace))
                }
                // inside a word it marks nothing
                '_' => {
                    !(before.is_some_and(char::is_alphanumeric)
                        && after.is_some_and(char::is_alphanumeric))
                }
                '~' => self.tildes,
                '|' => self.place == Place::Cell,
                '<' => after.is_some_and(|after| {
                    after.is_ascii_alphabetic() || matches!(after, '/' | '!' | '?')
                }),
                '&' => is_entity(&characters[index + 1..]),
                _ => false,
            };
            if escape {
                self.out.push('\\');
            }
            self.out.push(character);
            index += 1;
        }
    }

    /// Writes the start of a paragraph's line that would read as a block's start (`# `, `> `,
    /// `- `, `1. `, a rule) with its escape. Returns how many characters it wrote.
    fn block_start(&mut self, line: &[char]) -> usize {
        let blank_or_end = |index: usize| line.get(index).is_none_or(|next| next.is_whitespace());
        let Some(first) = line.first().copied() else {
            return 0;
        };
        match first {
            '#' => {
                let run = line.iter().take_while(|next| **next == '#').count();
                if run > 6 || !blank_or_end(run) {
                    return 0;
                }
            }
            '>' => {}
            // a list item, a rule, a heading's underline, or the rule under a table's header
            '-' | '+' | '=' | '|' | ':' => {
                let alone = line.iter().all(|next| *next == first || *next == ' ');
                let table_rule = line.contains(&'-')
                    && line
                        .iter()
                        .all(|next| matches!(next, '-' | ':' | '|' | ' '));
                let item = matches!(first, '-' | '+') && blank_or_end(1);
                if !(item || table_rule || alone && matches!(first, '-' | '=')) {
                    return 0;
                }
            }
            '0'..='9' => {
                let digits = line.iter().take_while(|next| next.is_ascii_digit()).count();
                let numbered = digits <= 9
                    && matches!(line.get(digits), Some('.' | ')'))
                    && blank_or_end(digits + 1);
                if !numbered {
                    return 0;
                }
                self.out.extend(&line[..digits]);
                self.out.push('\\');
                self.out.push(line[digits]);
                return digits + 1;
            }
            _ => return 0,
        }
        self.out.push('\\');
        self.out.push(first);
        1
    }
}

/// Whether `&` before `rest` starts a character entity (`&amp;`, `&#38;`).
fn is_entity(rest: &[char]) -> bool {
    let name = rest
        .iter()
        .skip(usize::from(rest.first() == Some(&'#')))
        .take_while(|character| character.is_ascii_alphanumeric())
        .count();
    let length = name + usize::from(rest.first() == Some(&'#'));
    name > 0 && rest.get(length) == Some(&';')
}

/// Inline code between more backticks than it has in a row.
fn code_span(code: &str) -> String {
    let fence = "`".repeat(longest_run(code, '`') + 1);
    // a blank keeps the code's own backtick, or its blanks at both ends, apart from the fence
    let pad = code.starts_with('`')
        || code.ends_with('`')
        || (code.starts_with(' ') && code.ends_with(' ') && !code.trim().is_empty());
    let pad = if pad { " " } else { "" };
    format!("{fence}{pad}{code}{pad}{fence}")
}

fn longest_run(text: &str, of: char) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for character in text.chars() {
        run = if character == of { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// A link's address as Markdown takes it: between `<` and `>` when it has blanks or brackets.
fn link_target(url: &str) -> String {
    if url.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url.to_owned()
    }
}

fn blocks_markdown(blocks: &[Block], tight: bool) -> String {
    blocks
        .iter()
        .map(block_markdown)
        .collect::<Vec<_>>()
        .join(if tight { "\n" } else { "\n\n" })
}

fn block_markdown(block: &Block) -> String {
    match block {
        Block::Paragraph(spans) => Inline::write(spans, Place::Paragraph),
        Block::Heading { level, spans } => format!(
            "{} {}",
            "#".repeat(usize::from((*level).clamp(1, 6))),
            Inline::write(spans, Place::Heading)
        ),
        Block::Quote(blocks) => blocks_markdown(blocks, false)
            .split('\n')
            .map(|line| {
                if line.is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Block::List { start, items } => {
            let tight = is_tight(items);
            items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let marker = match start {
                        Some(start) => format!("{}. ", start + index),
                        None => "- ".to_owned(),
                    };
                    let task = match item.task {
                        Some(true) => "[x] ",
                        Some(false) => "[ ] ",
                        None => "",
                    };
                    // the item's first line behind its marker, the others under its text
                    let pad = " ".repeat(marker.len());
                    let body = blocks_markdown(&item.blocks, tight);
                    let lines: Vec<String> = body
                        .split('\n')
                        .enumerate()
                        .map(|(line, text)| match (line, text.is_empty()) {
                            (0, _) => format!("{marker}{task}{text}"),
                            (_, true) => String::new(),
                            (_, false) => format!("{pad}{text}"),
                        })
                        .collect();
                    lines.join("\n").trim_end().to_owned()
                })
                .collect::<Vec<_>>()
                .join(if tight { "\n" } else { "\n\n" })
        }
        Block::Code(code) => fenced(code.language.as_deref(), &code.shown()),
        Block::Math(tex) => fenced(Some("latex"), tex),
        Block::Table(table) => table_markdown(table),
        Block::Rule => "---".to_owned(),
    }
}

/// Code between fences of more backticks than it has in a row.
fn fenced(language: Option<&str>, code: &str) -> String {
    let fence = "`".repeat(longest_run(code, '`').max(2) + 1);
    format!("{fence}{}\n{code}\n{fence}", language.unwrap_or_default())
}

fn table_markdown(table: &Table) -> String {
    let row = |cells: &[Vec<Span>]| {
        let cells: Vec<String> = cells
            .iter()
            .map(|cell| Inline::write(cell, Place::Cell))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let rule: Vec<&str> = (0..table.header.len())
        .map(|index| match table.alignments.get(index) {
            Some(Alignment::Left) => ":--",
            Some(Alignment::Center) => ":-:",
            Some(Alignment::Right) => "--:",
            Some(Alignment::None) | None => "---",
        })
        .collect();
    let mut lines = vec![row(&table.header), format!("| {} |", rule.join(" | "))];
    lines.extend(table.rows.iter().map(|cells| row(cells)));
    lines.join("\n")
}

impl MessageDoc {
    /// The document as an HTML fragment, block by block.
    pub fn to_html(&self, options: &HtmlOptions) -> String {
        let mut html = Html {
            options,
            out: String::new(),
        };
        html.blocks(&self.blocks, false);
        html.out
    }

    /// The document as Markdown that reads back as the same document: text that Markdown
    /// would take for markup is escaped; mentions, channels, hashtags and emoji are written as
    /// they were typed.
    pub fn to_markdown(&self) -> String {
        blocks_markdown(&self.blocks, false)
    }
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
