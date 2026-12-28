//! 消息只生成文字和有限的样式。资源地址不会交给渲染引擎加载。
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};
use serde::Serialize;
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub quote: bool,
    pub link: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub text: String,
    #[serde(flatten)]
    pub style: Style,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RichText {
    pub runs: Vec<Run>,
    #[serde(skip)]
    pub links: Vec<String>,
    #[serde(skip)]
    pub blocks: Vec<String>,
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

impl RichText {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    fn push(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.style == style
        {
            last.text.push_str(text);
        } else {
            self.runs.push(Run {
                text: text.into(),
                style,
            });
        }
    }

    fn break_line(&mut self) {
        if self.runs.last().is_some_and(|r| !r.text.ends_with('\n')) {
            self.push("\n", Style::default());
        }
    }

    fn link(&mut self, raw: &str) -> Option<usize> {
        let url = public_url(raw)?;
        if let Some(index) = self.links.iter().position(|u| *u == url) {
            return Some(index);
        }
        let id = self.links.len();
        self.links.push(url);
        Some(id)
    }

    fn auto_links(&mut self, mut s: &str, style: Style) {
        while let Some((start, end)) = find_url(s) {
            self.push(&s[..start], style);
            let part = &s[start..end];
            let link = self.link(part);
            self.push(part, Style { link, ..style });
            s = &s[end..];
        }
        self.push(s, style);
    }

    pub fn parse(source: &str, markdown: bool) -> Self {
        let mut out = Self::default();
        if !markdown {
            out.auto_links(source, Style::default());
            return out;
        }
        let mut lists = Vec::new();
        let mut parents = Vec::new();
        let mut style = Style::default();
        let mut literal = false;
        let options =
            Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
        // 解析器会在下划线等字符处切开文字，合并后才能识别完整的网址。
        for event in TextMergeStream::new(Parser::new_ext(source, options)) {
            match event {
                Event::Start(tag) => {
                    parents.push((style, literal));
                    match tag {
                        Tag::Strong | Tag::TableHead => style.bold = true,
                        Tag::Heading { .. } => {
                            out.break_line();
                            style.bold = true;
                        }
                        Tag::Emphasis => style.italic = true,
                        Tag::Strikethrough => style.strike = true,
                        Tag::CodeBlock(_) => {
                            out.break_line();
                            style.code = true;
                            out.blocks.push(String::new());
                        }
                        Tag::Link { dest_url, .. } if !literal => {
                            style.link = out.link(&dest_url);
                            literal = true;
                        }
                        Tag::Image { .. } => literal = true,
                        Tag::BlockQuote(_) => {
                            out.break_line();
                            style.quote = true;
                            out.push("│ ", style);
                        }
                        Tag::List(n) => lists.push(n),
                        Tag::Item => {
                            out.break_line();
                            if let Some(Some(n)) = lists.last_mut() {
                                out.push(&format!("{n}. "), style);
                                *n = n.saturating_add(1);
                            } else {
                                out.push("• ", style);
                            }
                        }
                        _ => {}
                    }
                }
                Event::End(tag) => {
                    (style, literal) = parents.pop().unwrap();
                    match tag {
                        TagEnd::List(_) => {
                            lists.pop();
                            out.break_line();
                        }
                        TagEnd::Paragraph
                        | TagEnd::Heading(_)
                        | TagEnd::CodeBlock
                        | TagEnd::BlockQuote(_)
                        | TagEnd::TableRow
                        | TagEnd::TableHead => out.break_line(),
                        TagEnd::TableCell => out.push("  ", style),
                        _ => {}
                    }
                }
                Event::Text(t) if style.code => {
                    out.blocks.last_mut().unwrap().push_str(&t);
                    out.push(&t, style);
                }
                Event::Text(t) if !literal => out.auto_links(&t, style),
                Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => out.push(&t, style),
                Event::Code(t) => out.push(
                    &t,
                    Style {
                        code: true,
                        ..style
                    },
                ),
                Event::SoftBreak | Event::HardBreak => out.push("\n", style),
                Event::Rule => {
                    out.break_line();
                    out.push("────\n", style);
                }
                Event::TaskListMarker(done) => out.push(if done { "☑ " } else { "☐ " }, style),
                _ => {}
            }
        }
        if let Some(last) = out.runs.last_mut()
            && last.text.ends_with('\n')
        {
            last.text.pop();
            if last.text.is_empty() {
                out.runs.pop();
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_styles_and_code_have_copyable_text() {
        let body = RichText::parse(
            "# 标题\n\n**粗 *斜*** 与 ~~删除~~\n\n```rs\nlet s = \"https://example.org\";\n```",
            true,
        );
        assert_eq!(
            body.text(),
            "标题\n粗 斜 与 删除\nlet s = \"https://example.org\";"
        );
        assert!(
            body.runs
                .iter()
                .any(|r| r.text == "斜" && r.style.bold && r.style.italic)
        );
        assert!(body.runs.iter().any(|r| r.text == "删除" && r.style.strike));
        assert_eq!(body.blocks, ["let s = \"https://example.org\";\n"]);
        assert!(body.links.is_empty());
    }

    #[test]
    fn inert_resources_and_restricted_links() {
        let s = "![图](https://example.org/image) <img src='x'> [错误](javascript:alert) [文档](HTTPS://EXAMPLE.org/) `https://example.org`";
        let body = RichText::parse(s, true);
        assert_eq!(body.links, ["https://example.org/"]);
        assert_eq!(
            body.text(),
            "图 <img src='x'> 错误 文档 https://example.org"
        );
        assert!(
            body.runs
                .iter()
                .any(|r| r.text == "文档" && r.style.link == Some(0))
        );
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
        let s = "查阅 HTTPS://example.org/(a))。另见https://example.org/文档！nhttp://host";
        let body = RichText::parse(s, false);
        assert_eq!(body.text(), s);
        assert_eq!(
            body.links,
            [
                "https://example.org/(a)",
                "https://example.org/%E6%96%87%E6%A1%A3"
            ]
        );
    }

    #[test]
    fn parentheses_belong_to_a_url_only_when_balanced() {
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        for (source, links) in [
            (wiki.to_string(), vec![wiki]),
            (format!("{wiki}."), vec![wiki]),
            (format!("(见 {wiki})."), vec![wiki]),
            (format!("({wiki})"), vec![wiki]),
            (format!("({wiki})然后"), vec![wiki]),
            (format!("**{wiki}**"), vec![wiki]),
            (
                "(https://a.example/x),(https://b.example/y_z)".into(),
                vec!["https://a.example/x", "https://b.example/y_z"],
            ),
            ("(https://a.example/x?)".into(), vec!["https://a.example/x"]),
            ("https://user@a.example/x_(y)".into(), vec![]),
        ] {
            for markdown in [false, true] {
                let body = RichText::parse(&source, markdown);
                if source.starts_with("**") && !markdown {
                    continue;
                }
                assert_eq!(body.links, links, "{source} markdown={markdown}");
                let linked: String = body
                    .runs
                    .iter()
                    .filter(|r| r.style.link.is_some())
                    .map(|r| r.text.as_str())
                    .collect();
                assert_eq!(linked, links.concat(), "{source} markdown={markdown}");
            }
        }
    }
}
