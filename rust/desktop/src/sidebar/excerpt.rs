//! 搜索结果中的摘要：定位、截取和标出匹配文字。
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime};
use unicode_segmentation::UnicodeSegmentation;

/// 逐字符转小写，字符数不变，因此位置可以直接用于原文。
fn lower(text: &str) -> Vec<char> {
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

fn find(text: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    text.windows(needle.len()).position(|part| part == needle)
}

/// 每个字素开头的字符序号，最后一项是总字符数。
fn boundaries(text: &str) -> Vec<usize> {
    let mut at = 0;
    let mut starts = vec![0];
    for part in text.graphemes(true) {
        at += part.chars().count();
        starts.push(at);
    }
    starts
}

pub(super) fn simplified(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn contains(text: &str, query: &str) -> bool {
    find(&lower(text), &lower(query)).is_some()
}

/// 消息正文中第一处匹配附近的文字，没有匹配时为 None。
pub(super) fn around_match(body: &str, query: &str) -> Option<String> {
    const BEFORE: usize = 32;
    const LENGTH: usize = 160;
    let found = find(&lower(body), &lower(query))?;
    let starts = boundaries(body);
    let from = found.saturating_sub(BEFORE);
    let start = starts[starts.partition_point(|&at| at <= from) - 1];
    let wanted = start + LENGTH;
    let end = starts.iter().copied().find(|&at| at >= wanted);
    let mut text: String = body
        .chars()
        .skip(start)
        .take(end.map_or(usize::MAX, |end| end - start))
        .collect();
    if end.is_some_and(|end| end < body.chars().count()) {
        text.push('…');
    }
    Some(text)
}

/// 匹配处离开头太远时从它前面几个字开始显示。`width` 返回文字的显示宽度。
pub(super) fn near_match(
    text: String,
    query: &str,
    room: f32,
    width: impl Fn(&str) -> f32,
) -> String {
    const KEEP: usize = 8;
    let Some(found) = find(&lower(&text), &lower(query)).filter(|&at| at > 0) else {
        return text;
    };
    let before: String = text.chars().take(found).collect();
    if width(&before) <= room / 3. {
        return text;
    }
    let starts = boundaries(&text);
    let grapheme = starts.partition_point(|&at| at < found);
    let start = starts[grapheme.saturating_sub(KEEP)];
    let rest: String = text.chars().skip(start).collect();
    format!("…{rest}")
}

/// 把文字切成匹配和不匹配的片段。
pub(super) fn pieces(text: &str, query: &str) -> Vec<(String, bool)> {
    let original: Vec<char> = text.chars().collect();
    let (text, needle) = (lower(text), lower(query));
    let mut pieces = Vec::new();
    let mut at = 0;
    while let Some(offset) = find(&text[at..], &needle) {
        let found = at + offset;
        if offset > 0 {
            pieces.push((original[at..found].iter().collect(), false));
        }
        at = found + needle.len();
        pieces.push((original[found..at].iter().collect(), true));
    }
    if at < original.len() {
        pieces.push((original[at..].iter().collect(), false));
    }
    pieces
}

pub(super) fn time(millis: i64) -> String {
    DateTime::from_timestamp_millis(millis).map_or_else(String::new, |time| {
        label(
            time.with_timezone(&Local).naive_local(),
            Local::now().date_naive(),
        )
    })
}

fn label(time: NaiveDateTime, today: NaiveDate) -> String {
    let date = time.date();
    let clock = time.format("%H:%M");
    if date == today {
        clock.to_string()
    } else if Some(date) == today.pred_opt() {
        format!("昨天 {clock}")
    } else if date.year() == today.year() {
        format!("{}月{}日 {clock}", date.month(), date.day())
    } else {
        format!("{}/{}/{} {clock}", date.year(), date.month(), date.day())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_ignore_case_and_keep_the_original_text() {
        let piece = |text: &str, hit| (text.to_owned(), hit);
        assert_eq!(
            pieces("改 Draft 和 draft", "DRAFT"),
            [
                piece("改 ", false),
                piece("Draft", true),
                piece(" 和 ", false),
                piece("draft", true)
            ]
        );
        assert_eq!(pieces("正文", ""), [piece("正文", false)]);
        assert!(contains("Alice", "aLI") && !contains("Alice", "bob"));
    }

    #[test]
    fn distant_matches_start_eight_graphemes_earlier() {
        let count = |text: &str| text.chars().count() as f32;
        let text = format!("{}👩‍💻目标", "字".repeat(20));
        assert_eq!(
            near_match(text.clone(), "目标", 30., count),
            format!("…{}👩‍💻目标", "字".repeat(7))
        );
        assert_eq!(near_match(text.clone(), "目标", 90., count), text);
        assert_eq!(near_match(text.clone(), "没有", 30., count), text);
    }

    #[test]
    fn long_bodies_are_cut_around_the_match() {
        let body = format!("{}目标{}", "前".repeat(50), "后".repeat(200));
        let text = around_match(&body, "目标").unwrap();
        assert!(text.starts_with(&"前".repeat(32)) && text.ends_with("后…"));
        assert_eq!(text.chars().count(), 161);
        assert_eq!(around_match("短消息", "消").as_deref(), Some("短消息"));
        assert_eq!(around_match("短消息", "长"), None);
    }

    #[test]
    fn times_name_yesterday_and_omit_the_current_year() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let at = |y, m, d| {
            let day = NaiveDate::from_ymd_opt(y, m, d).unwrap();
            label(day.and_hms_opt(8, 5, 0).unwrap(), today)
        };
        assert_eq!(at(2026, 3, 1), "08:05");
        assert_eq!(at(2026, 2, 28), "昨天 08:05");
        assert_eq!(at(2026, 1, 9), "1月9日 08:05");
        assert_eq!(at(2025, 12, 31), "2025/12/31 08:05");
    }
}
