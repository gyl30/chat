//! 同一条消息的几份快照可能乱序到达，正文、回应、投票和引用各按自己的版本取较新的一份。
use crate::MessageRevision;
use serde_json::Value;

fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

pub fn quote(quote: &mut Value, source: &Value) {
    if MessageRevision::of(source) > MessageRevision::of(quote) {
        quote["text"] = source["text"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(160)
            .collect::<String>()
            .into();
        quote["deleted"] = source["deleted"].clone();
        quote["edited_at"] = source["edited_at"].clone();
    }
}

pub fn reactions(row: &mut Value, other: &Value) -> bool {
    if row["deleted"] == true
        || number(&other["reaction_revision"]) <= number(&row["reaction_revision"])
    {
        return false;
    }
    row["reaction_revision"] = other["reaction_revision"].clone();
    row["reactions"] = other["reactions"].clone();
    true
}

pub fn summary(row: &mut Value, summary: &Value) -> bool {
    if row["content"] != "poll"
        || row["deleted"] == true
        || number(&summary["revision"]) <= number(&row["poll"]["revision"])
    {
        return false;
    }
    row["poll"] = summary.clone();
    true
}

pub fn message(row: &mut Value, other: &Value) {
    if row["deleted"] == true {
        return;
    }
    if other["deleted"] == true {
        row.clone_from(other);
        return;
    }
    if MessageRevision::of(other) > MessageRevision::of(row) {
        for key in ["text", "edited_at", "markdown", "mentions", "mention_all"] {
            row[key] = other[key].clone();
        }
    }
    reactions(row, other);
    summary(row, &other["poll"]);
    if row["reply"]["id"].is_number() && row["reply"]["id"] == other["reply"]["id"] {
        quote(&mut row["reply"], &other["reply"]);
    }
}
