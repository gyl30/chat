use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

pub fn conversation_preview(last: &Value) -> String {
    if last["deleted"] == true {
        return "消息已撤回".into();
    }
    let file = &last["attachment"];
    if let Some(ms) = file["voice"]["duration_ms"].as_i64() {
        let seconds = (ms / 1000).max(1);
        return format!("[语音] {}:{:02}", seconds / 60, seconds % 60);
    }
    if file.is_object() {
        let kind = if file["media_type"]
            .as_str()
            .is_some_and(|s| s.starts_with("image/"))
        {
            "[图片] "
        } else {
            "[文件] "
        };
        let caption = last["caption"].as_str().unwrap_or_default();
        if !caption.is_empty() {
            return single_line(kind, caption);
        }
        let mut preview = single_line(kind, file["filename"].as_str().unwrap_or_default());
        preview.retain(|c| !chat_protocol::directional(c));
        return preview;
    }
    let prefix = if last["content"] == "poll" {
        "[投票] "
    } else {
        ""
    };
    single_line(prefix, last["text"].as_str().unwrap_or_default())
}

fn single_line(prefix: &str, text: &str) -> String {
    let mut line = String::with_capacity(prefix.len() + text.len());
    line.push_str(prefix);
    line.extend(text.chars().map(|c| match c {
        '\r' | '\n' | '\t' => ' ',
        _ => c,
    }));
    line
}

pub fn pinned_summary(author: &str, text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("置顶消息 · {author}：{}", utf16_prefix(&line, 80))
}

/// 与 QString 的长度单位一致，且不在组合字符或表情序列中间截断。
pub fn utf16_prefix(text: &str, limit: usize) -> &str {
    let mut units = 0;
    for (start, cluster) in text.grapheme_indices(true) {
        units += cluster.encode_utf16().count();
        if units > limit {
            return &text[..start];
        }
    }
    text
}

pub fn preview_prefix(text: &str, limit: usize) -> &str {
    match text.grapheme_indices(true).nth(limit) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pinned_preview_collapses_spaces_and_ends_on_a_whole_grapheme() {
        assert_eq!(
            pinned_summary("小陈", "  今天\n   一起\t去  "),
            "置顶消息 · 小陈：今天 一起 去"
        );
        let prefix = "甲".repeat(75);
        assert_eq!(
            pinned_summary("小陈", &format!("{prefix}👩‍💻乙")),
            format!("置顶消息 · 小陈：{prefix}👩‍💻")
        );
        assert_eq!(
            pinned_summary("小陈", &format!("{prefix}乙👩‍💻")),
            format!("置顶消息 · 小陈：{prefix}乙")
        );
    }

    #[test]
    fn attachment_preview_uses_the_caption_or_a_safe_filename() {
        let mut last = json!({
            "attachment":{"media_type":"image/png","filename":"a\u{202e}.png","object_key":"private"},
            "caption":"设计\n初稿",
            "text":"internal"
        });
        assert_eq!(conversation_preview(&last), "[图片] 设计 初稿");
        last["caption"] = Value::Null;
        assert_eq!(conversation_preview(&last), "[图片] a.png");
        last["attachment"]["media_type"] = "application/pdf".into();
        last["attachment"]["filename"] = "进度\u{2066}.pdf".into();
        assert_eq!(conversation_preview(&last), "[文件] 进度.pdf");
        last["deleted"] = true.into();
        assert_eq!(conversation_preview(&last), "消息已撤回");
    }

    #[test]
    fn voice_uses_minutes_and_whole_seconds_even_for_short_clips() {
        for (ms, expected) in [(125, "[语音] 0:01"), (65_999, "[语音] 1:05")] {
            let last = json!({"attachment":{"voice":{"duration_ms":ms},"filename":"audio.aac"}});
            assert_eq!(conversation_preview(&last), expected);
        }
    }

    #[test]
    fn text_and_polls_use_one_line_without_splitting_emoji() {
        assert_eq!(conversation_preview(&Value::Null), "");
        assert_eq!(conversation_preview(&json!({"text":"a\tb"})), "a b");
        let poll = conversation_preview(&json!({"content":"poll","text":"今天👩‍💻吗？"}));
        assert_eq!(poll, "[投票] 今天👩‍💻吗？");
        assert_eq!(preview_prefix(&poll, 8), "[投票] 今天👩‍💻");
    }
}
