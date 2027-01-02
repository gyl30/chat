//! 消息只生成文字和有限的样式。资源地址不会交给渲染引擎加载。
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeWithOffset};
use std::ops::Range;
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub mention: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

pub type Runs = Vec<Run>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Marker {
    Disc,
    Circle,
    Square,
    Number(u64),
    Task(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    Heading(u8),
    /// 代码块，正文是唯一一段文字。
    Code {
        language: String,
    },
    Rule,
    /// 第一行是表头。
    Table(Vec<Vec<Runs>>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub quote: u8,
    pub indent: u8,
    pub marker: Option<Marker>,
    pub runs: Runs,
}

impl Block {
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }
}

pub fn public_url(raw: &str) -> Option<String> {
    if raw
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || rest.starts_with('/')
    {
        return None;
    }
    let parsed = Url::parse(raw).ok()?;
    if !parsed.has_host() || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(parsed.into())
}

pub fn task_command(raw: &str) -> Option<String> {
    let path = raw.strip_prefix("chat-action:/")?;
    let (verb, number) = path
        .split_once('/')
        .map_or((path, None), |(verb, n)| (verb, Some(n)));
    match verb {
        "status" | "cancel" | "retry" => {}
        "approve" | "reject" | "pause" | "resume" | "merge" if number.is_some() => {}
        _ => return None,
    }
    match number {
        None => Some(format!("/{verb}")),
        Some(n) if !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()) => {
            Some(format!("/{verb} {}", n.parse::<i64>().ok()?))
        }
        _ => None,
    }
}

pub fn open_link(raw: &str) -> bool {
    public_url(raw).is_some_and(|url| webbrowser::open(&url).is_ok())
}

fn find_url(s: &str) -> Option<(usize, usize)> {
    for (sep, _) in s.match_indices("://") {
        let Some(start) = [5, 4]
            .into_iter()
            .filter_map(|n| sep.checked_sub(n))
            .find(|&i| {
                s.get(i..sep).is_some_and(|p| {
                    p.eq_ignore_ascii_case("http") || p.eq_ignore_ascii_case("https")
                })
            })
        else {
            continue;
        };
        if s[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || "_+./:-".contains(c)) {
            continue;
        }
        let raw = s[start..]
            .split(|c: char| c.is_whitespace() || "<>\"“”‘’《》，。！？；：…、（）【】".contains(c))
            .next()?;
        // 没有对应左括号的右括号属于正文，网址到此为止。
        let mut open = 0;
        let end = raw.find(|c| {
            match c {
                '(' => open += 1,
                ')' if open == 0 => return true,
                ')' => open -= 1,
                _ => {}
            }
            false
        });
        let candidate = raw[..end.unwrap_or(raw.len())].trim_end_matches(|c| ".,;:!?'".contains(c));
        return Some((start, start + candidate.len()));
    }
    None
}

fn push(runs: &mut Runs, text: &str, style: Style, link: Option<String>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.style == style
        && last.link == link
    {
        last.text.push_str(text);
    } else {
        runs.push(Run {
            text: text.into(),
            style,
            link,
        });
    }
}

fn push_linked(runs: &mut Runs, mut text: &str, style: Style) {
    while let Some((start, end)) = find_url(text) {
        push(runs, &text[..start], style, None);
        let part = &text[start..end];
        push(runs, part, style, public_url(part));
        text = &text[end..];
    }
    push(runs, text, style, None);
}

/// 普通文字，其中的网址可以点按。
pub fn linked(text: &str) -> Runs {
    let mut runs = Runs::new();
    push_linked(&mut runs, text, Style::default());
    runs
}

pub fn plain(text: &str) -> Runs {
    let mut runs = Runs::new();
    push(&mut runs, text, Style::default(), None);
    runs
}

/// 把提到成员的 @名称 标为提及。名称前后紧接文字时不算提及。
pub fn mark_mentions(runs: &mut Runs, names: &[&str]) {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '@';
    for name in names.iter().filter(|name| !name.is_empty()) {
        let label = format!("@{name}");
        *runs = std::mem::take(runs)
            .into_iter()
            .flat_map(|run| {
                let mut parts = Runs::new();
                let mut rest = 0;
                for (start, found) in run.text.match_indices(&label) {
                    let end = start + found.len();
                    if run.text[..start].ends_with(word) || run.text[end..].starts_with(word) {
                        continue;
                    }
                    push(
                        &mut parts,
                        &run.text[rest..start],
                        run.style,
                        run.link.clone(),
                    );
                    let style = Style {
                        mention: true,
                        ..run.style
                    };
                    push(&mut parts, found, style, run.link.clone());
                    rest = end;
                }
                push(&mut parts, &run.text[rest..], run.style, run.link.clone());
                parts
            })
            .collect();
    }
}

struct List {
    number: Option<u64>,
    bullet: Marker,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    runs: Runs,
    lists: Vec<List>,
    marker: Option<Marker>,
    quote: usize,
    style: Style,
    link: Option<String>,
    /// 链接和图片说明里的文字不再识别网址。
    literal: bool,
}

impl Builder {
    fn push(&mut self, kind: Kind) {
        self.blocks.push(Block {
            kind,
            quote: self.quote.min(6) as u8,
            indent: self.lists.len().min(6) as u8,
            marker: self.marker.take(),
            runs: std::mem::take(&mut self.runs),
        });
    }

    fn flush(&mut self) {
        if !self.runs.is_empty() || self.marker.is_some() {
            self.push(Kind::Text);
        }
    }

    fn text(&mut self, text: &str) {
        if self.literal {
            push(&mut self.runs, text, self.style, self.link.clone());
        } else {
            push_linked(&mut self.runs, text, self.style);
        }
    }
}

fn bullet(source: &str) -> Marker {
    match source.trim_start().chars().next() {
        Some('*') => Marker::Circle,
        Some('+') => Marker::Square,
        _ => Marker::Disc,
    }
}

/// 解析 Markdown。HTML 按原文显示，图片只显示说明文字。
pub fn markdown(source: &str) -> Vec<Block> {
    let mut out = Builder::default();
    let mut parents: Vec<(Style, Option<String>, bool)> = Vec::new();
    let mut table: Vec<Vec<Runs>> = Vec::new();
    let mut language = String::new();
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    // 解析器会在下划线等字符处切开文字，合并后才能识别完整的网址。
    let events = TextMergeWithOffset::new(Parser::new_ext(source, options).into_offset_iter());
    for (event, Range { start, end }) in events {
        match event {
            Event::Start(tag) => {
                parents.push((out.style, out.link.clone(), out.literal));
                match tag {
                    Tag::Strong => out.style.bold = true,
                    Tag::TableHead => {
                        out.style.bold = true;
                        table.push(Vec::new());
                    }
                    Tag::TableRow => table.push(Vec::new()),
                    Tag::Emphasis => out.style.italic = true,
                    Tag::Strikethrough => out.style.strike = true,
                    Tag::Heading { .. } => {
                        out.flush();
                        out.style.bold = true;
                    }
                    Tag::Paragraph | Tag::HtmlBlock | Tag::Table(_) => {
                        if !out.runs.is_empty() {
                            out.flush();
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        language = match kind {
                            CodeBlockKind::Fenced(info) => {
                                info.split_whitespace().next().unwrap_or_default().into()
                            }
                            CodeBlockKind::Indented => String::new(),
                        };
                        if !out.runs.is_empty() {
                            out.flush();
                        }
                        out.style = Style {
                            code: true,
                            ..Style::default()
                        };
                        out.literal = true;
                    }
                    Tag::Link { dest_url, .. } if !out.literal => {
                        let raw = &source[start..end];
                        if task_command(&dest_url).is_some()
                            && (start == 0 || source[..start].ends_with('\n'))
                            && source[end..]
                                .split('\n')
                                .next()
                                .is_some_and(|rest| rest.trim().is_empty())
                            && raw.starts_with('[')
                            && raw.ends_with(&format!("]({dest_url})"))
                        {
                            out.style.bold = true;
                            out.link = Some(dest_url.into_string());
                        } else {
                            out.link = public_url(&dest_url);
                        }
                        out.literal = true;
                    }
                    Tag::Image { .. } => out.literal = true,
                    Tag::BlockQuote(_) => {
                        out.flush();
                        out.quote += 1;
                    }
                    Tag::List(number) => {
                        out.flush();
                        out.lists.push(List {
                            number,
                            bullet: bullet(&source[start..]),
                        });
                    }
                    Tag::Item => {
                        out.flush();
                        out.marker = out.lists.last_mut().map(|list| match &mut list.number {
                            Some(number) => {
                                let shown = *number;
                                *number = number.saturating_add(1);
                                Marker::Number(shown)
                            }
                            None => list.bullet,
                        });
                    }
                    _ => {}
                }
            }
            Event::End(tag) => {
                (out.style, out.link, out.literal) = parents.pop().unwrap_or_default();
                match tag {
                    TagEnd::Paragraph => out.push(Kind::Text),
                    TagEnd::HtmlBlock => {
                        if let Some(last) = out.runs.last_mut() {
                            last.text.truncate(last.text.trim_end().len());
                        }
                        out.push(Kind::Text);
                    }
                    TagEnd::Heading(level) => out.push(Kind::Heading(level as u8)),
                    TagEnd::CodeBlock => {
                        if let Some(last) = out.runs.last_mut()
                            && last.text.ends_with('\n')
                        {
                            last.text.pop();
                        }
                        out.push(Kind::Code {
                            language: std::mem::take(&mut language),
                        });
                    }
                    TagEnd::Item => out.flush(),
                    TagEnd::List(_) => {
                        out.lists.pop();
                    }
                    TagEnd::BlockQuote(_) => {
                        out.flush();
                        out.quote -= 1;
                    }
                    TagEnd::TableCell => {
                        let cell = std::mem::take(&mut out.runs);
                        if let Some(row) = table.last_mut() {
                            row.push(cell);
                        }
                    }
                    TagEnd::Table => out.push(Kind::Table(std::mem::take(&mut table))),
                    _ => {}
                }
            }
            Event::Text(text) if out.style.code => push(&mut out.runs, &text, out.style, None),
            Event::Text(text) => out.text(&text),
            Event::Html(text) | Event::InlineHtml(text) => {
                push(&mut out.runs, &text, out.style, None);
            }
            Event::Code(text) => {
                let style = Style {
                    code: true,
                    ..out.style
                };
                push(&mut out.runs, &text, style, out.link.clone());
            }
            Event::SoftBreak => out.text(" "),
            Event::HardBreak => out.text("\n"),
            Event::Rule => {
                out.flush();
                out.push(Kind::Rule);
            }
            Event::TaskListMarker(done) => out.marker = Some(Marker::Task(done)),
            _ => {}
        }
    }
    out.flush();
    out.blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks.iter().map(Block::text).collect()
    }

    fn links(runs: &[Run]) -> Vec<(&str, &str)> {
        runs.iter()
            .filter_map(|run| Some((run.text.as_str(), run.link.as_deref()?)))
            .collect()
    }

    #[test]
    fn task_buttons_accept_only_standalone_literal_commands() {
        let blocks = markdown(
            "[状态](chat-action:/status)\n[取消](chat-action:/cancel/42)\n\n行内 [错误](chat-action:/retry)\n\n```\n[错误](chat-action:/retry)\n```",
        );
        let actions: Vec<_> = blocks.iter().flat_map(|b| links(&b.runs)).collect();
        assert_eq!(
            actions,
            [
                ("状态", "chat-action:/status"),
                ("取消", "chat-action:/cancel/42")
            ]
        );
        assert_eq!(task_command(actions[0].1).as_deref(), Some("/status"));
        assert_eq!(task_command(actions[1].1).as_deref(), Some("/cancel 42"));
        assert_eq!(
            task_command("chat-action:/retry/7").as_deref(),
            Some("/retry 7")
        );
        for verb in ["approve", "reject", "pause", "resume", "merge"] {
            assert!(task_command(&format!("chat-action:/{verb}")).is_none());
            let command = format!("/{verb} 42");
            assert_eq!(
                task_command(&format!("chat-action:/{verb}/42")),
                Some(command)
            );
        }
        for path in [
            "approve",
            "reject/0",
            "cancel/0",
            "cancel/01",
            "run",
            "cancel/1?next=2",
            "retry/%31",
            "retry/9223372036854775808",
            "status/+1",
            "retry/1\n",
        ] {
            let url = format!("chat-action:/{path}");
            assert!(task_command(&url).is_none());
            assert!(public_url(&url).is_none());
        }
    }

    #[test]
    fn nested_styles_and_code_have_copyable_text() {
        let blocks = markdown(
            "# 标题\n\n**粗 *斜*** 与 ~~删除~~\n\n```rs x\nlet s = \"https://example.org\";\n```",
        );
        assert_eq!(
            texts(&blocks),
            ["标题", "粗 斜 与 删除", "let s = \"https://example.org\";"]
        );
        assert_eq!(blocks[0].kind, Kind::Heading(1));
        assert_eq!(
            blocks[2].kind,
            Kind::Code {
                language: "rs".into()
            }
        );
        let runs = &blocks[1].runs;
        assert!(
            runs.iter()
                .any(|r| r.text == "斜" && r.style.bold && r.style.italic)
        );
        assert!(runs.iter().any(|r| r.text == "删除" && r.style.strike));
        assert!(links(&blocks[2].runs).is_empty());
    }

    #[test]
    fn lists_and_quotes_keep_their_depth_and_markers() {
        let blocks = markdown("3. 甲\n   - 乙\n4. 丙\n\n- [x] 丁\n\n> 引\n>> 用\n\n尾");
        let shape: Vec<_> = blocks
            .iter()
            .map(|b| (b.text(), b.indent, b.quote, b.marker))
            .collect();
        assert_eq!(
            shape,
            [
                ("甲".into(), 1, 0, Some(Marker::Number(3))),
                ("乙".into(), 2, 0, Some(Marker::Disc)),
                ("丙".into(), 1, 0, Some(Marker::Number(4))),
                ("丁".into(), 1, 0, Some(Marker::Task(true))),
                ("引".into(), 0, 1, None),
                ("用".into(), 0, 2, None),
                ("尾".into(), 0, 0, None),
            ]
        );
    }

    #[test]
    fn deep_quotes_cap_visual_indent_and_restore_the_outer_depth() {
        let blocks = markdown(&format!("{} 嵌套\n\n> 单层\n\n尾", ">".repeat(256)));
        assert_eq!(
            blocks.iter().map(|b| b.quote).collect::<Vec<_>>(),
            [6, 1, 0]
        );
    }

    #[test]
    fn a_table_keeps_its_cells() {
        let blocks = markdown("| 甲 | 乙 |\n|---|---|\n| 1 | **2** |");
        let Kind::Table(rows) = &blocks[0].kind else {
            panic!("应为表格");
        };
        assert_eq!(rows.len(), 2);
        assert!(rows[0][0][0].style.bold);
        assert_eq!(rows[1][1][0].text, "2");
    }

    #[test]
    fn inert_resources_and_restricted_links() {
        let blocks = markdown(
            "![图](https://example.org/image) <img src='x'> [错误](javascript:alert) [文档](HTTPS://EXAMPLE.org/) `https://example.org`",
        );
        assert_eq!(
            texts(&blocks),
            ["图 <img src='x'> 错误 文档 https://example.org"]
        );
        assert_eq!(links(&blocks[0].runs), [("文档", "https://example.org/")]);
        for url in [
            "https://user@host",
            "file:///a",
            "https:///path",
            "http://host\n.com",
            "http://host:bad",
        ] {
            assert!(public_url(url).is_none());
        }
    }

    #[test]
    fn plain_urls_keep_balanced_parentheses_and_exclude_punctuation() {
        let source = "查阅 HTTPS://example.org/(a))。另见https://example.org/文档！nhttp://host";
        let runs = linked(source);
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            source
        );
        assert_eq!(
            links(&runs),
            [
                ("HTTPS://example.org/(a)", "https://example.org/(a)"),
                (
                    "https://example.org/文档",
                    "https://example.org/%E6%96%87%E6%A1%A3"
                )
            ]
        );
    }

    #[test]
    fn parentheses_belong_to_a_url_only_when_balanced() {
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        for (source, expected) in [
            (wiki.to_string(), vec![wiki]),
            (format!("{wiki}."), vec![wiki]),
            (format!("(见 {wiki})."), vec![wiki]),
            (format!("({wiki})然后"), vec![wiki]),
            (
                "(https://a.example/x),(https://b.example/y_z)".into(),
                vec!["https://a.example/x", "https://b.example/y_z"],
            ),
            ("(https://a.example/x?)".into(), vec!["https://a.example/x"]),
            ("https://user@a.example/x_(y)".into(), vec![]),
        ] {
            let blocks = markdown(&source);
            for runs in [&linked(&source), &blocks[0].runs] {
                let found: Vec<_> = links(runs).into_iter().map(|(text, _)| text).collect();
                assert_eq!(found, expected, "{source}");
            }
        }
    }

    #[test]
    fn mentions_need_word_boundaries() {
        let mut runs = plain("@chen 你好，@chenx 与 a@chen，再问@chen");
        mark_mentions(&mut runs, &["chen"]);
        let marked: Vec<_> = runs
            .iter()
            .map(|r| (r.text.as_str(), r.style.mention))
            .collect();
        assert_eq!(
            marked,
            [
                ("@chen", true),
                (" 你好，@chenx 与 a@chen，再问@chen", false)
            ]
        );
    }
}
