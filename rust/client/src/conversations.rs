//! 会话列表按置顶、活跃时间和编号倒序排列。
use serde_json::Value;

/// 一次同步后列表的变化。
#[derive(Clone, Debug, Default)]
pub struct ListUpdate {
    /// `conversations` 是完整列表，其余会话均已不在。
    pub replace: bool,
    pub conversations: Vec<Value>,
    pub removed: Vec<i64>,
    pub folders: Vec<Value>,
    /// 没有仍在进行的同步，列表与服务端一致。
    pub settled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListChange {
    Unchanged,
    /// 变化后的会话所在位置。
    Changed(usize),
    /// 本地信息不足以算出结果，需要同步。
    Unknown,
}

pub(crate) fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

fn order(room: &Value) -> (bool, i64, i64) {
    (
        room["pinned"] == true,
        int(&room["activity"]),
        int(&room["id"]),
    )
}

pub fn sort(rooms: &mut [Value]) {
    rooms.sort_by_key(|room| std::cmp::Reverse(order(room)));
}

/// 返回原位置，以及移除原行后的插入位置。
pub fn upsert(rooms: &mut Vec<Value>, room: Value) -> (Option<usize>, usize) {
    let from = rooms.iter().position(|old| old["id"] == room["id"]);
    if let Some(from) = from {
        rooms.remove(from);
    }
    let to = rooms.partition_point(|other| order(other) > order(&room));
    rooms.insert(to, room);
    (from, to)
}

/// 列表只需要摘要，与服务端截取的长度一致。
fn summary(message: &Value) -> Value {
    let mut last = message.clone();
    for key in ["text", "caption"] {
        if let Some(text) = last[key].as_str()
            && let Some((end, _)) = text.char_indices().nth(256)
        {
            last[key] = text[..end].into();
        }
    }
    last
}

pub(crate) fn mentions(message: &Value, user: i64) -> bool {
    message["mention_all"] == true
        || message["mentions"]
            .as_array()
            .is_some_and(|users| users.iter().any(|m| m["user"] == user))
}

pub(crate) fn receive_message(rooms: &mut Vec<Value>, message: &Value, user: i64) -> ListChange {
    let Some(from) = rooms
        .iter()
        .position(|room| room["id"] == message["conversation"])
    else {
        return ListChange::Unknown;
    };
    let last = int(&rooms[from]["last"]["id"]);
    let id = int(&message["id"]);
    if id == last && id > 0 {
        return ListChange::Unchanged;
    }
    if id < last || id <= 0 || message["hidden"] == true || message["deleted"] == true {
        return ListChange::Unknown;
    }
    let mut room = rooms[from].clone();
    if message["from"] != user {
        room["unread"] = int(&room["unread"]).saturating_add(1).into();
        if mentions(message, user) {
            room["unread_mention"] = true.into();
        }
    }
    // 与服务端写入消息时的算法一致。
    room["activity"] = int(&room["activity"])
        .saturating_add(1)
        .max(int(&message["timestamp"]))
        .into();
    room["hidden"] = false.into();
    room["last"] = summary(message);
    ListChange::Changed(upsert(rooms, room).1)
}

pub(crate) fn mark_read(rooms: &mut [Value], conversation: i64, message: i64) -> ListChange {
    let Some(index) = rooms.iter().position(|room| room["id"] == conversation) else {
        return ListChange::Unknown;
    };
    let room = &mut rooms[index];
    if int(&room["unread"]) == 0 {
        return ListChange::Unchanged;
    }
    if message < int(&room["last"]["id"]) {
        return ListChange::Unknown;
    }
    room["unread"] = 0.into();
    room["unread_mention"] = false.into();
    ListChange::Changed(index)
}

/// 消息被编辑或撤回后，所在会话的摘要、置顶消息或未读数是否可能随之变化。
pub(crate) fn shows(rooms: &[Value], message: &Value) -> bool {
    rooms
        .iter()
        .find(|room| room["id"] == message["conversation"])
        .is_none_or(|room| {
            int(&room["unread"]) > 0
                || room["last"]["id"] == message["id"]
                || room["last"]["reply"]["id"] == message["id"]
                || room["pinned_message"]["id"] == message["id"]
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rooms() -> Vec<Value> {
        vec![
            json!({"id":1,"pinned":true,"activity":10,"unread":0,"last":{"id":4}}),
            json!({"id":2,"activity":30,"unread":0,"last":{"id":9}}),
            json!({"id":3,"activity":20,"unread":2,"last":{"id":7},"hidden":true}),
        ]
    }

    #[test]
    fn a_new_message_moves_its_room_below_the_pinned_ones() {
        let mut list = rooms();
        let message = json!({"id":12,"conversation":3,"from":5,"timestamp":25,"text":"新消息",
            "mentions":[{"user":8}]});
        assert_eq!(
            receive_message(&mut list, &message, 8),
            ListChange::Changed(2),
            "活跃时间早于会话 2 时不越过它"
        );
        let message =
            json!({"id":13,"conversation":3,"from":8,"timestamp":40,"text":"字".repeat(300)});
        assert_eq!(
            receive_message(&mut list, &message, 8),
            ListChange::Changed(1)
        );
        assert_eq!(list[1]["id"], 3);
        assert_eq!(list[1]["unread"], 3, "自己发送的消息不计入未读");
        assert_eq!(list[1]["unread_mention"], true);
        assert_eq!(list[1]["hidden"], false);
        assert_eq!(list[1]["last"]["text"], "字".repeat(256));
        assert_eq!(
            receive_message(&mut list, &message, 8),
            ListChange::Unchanged
        );
        assert_eq!(list[1]["unread"], 3);
    }

    #[test]
    fn unknown_or_out_of_order_messages_need_a_sync() {
        for message in [
            json!({"id":12,"conversation":4,"from":5}),
            json!({"id":5,"conversation":2,"from":5}),
            json!({"id":12,"conversation":2,"from":5,"hidden":true}),
            json!({"id":12,"conversation":2,"from":5,"deleted":true}),
            json!({"conversation":2}),
        ] {
            let mut list = rooms();
            assert_eq!(receive_message(&mut list, &message, 8), ListChange::Unknown);
            assert_eq!(list, rooms());
        }
    }

    #[test]
    fn reading_only_clears_the_badge_through_the_last_message() {
        let mut list = rooms();
        assert_eq!(mark_read(&mut list, 2, 9), ListChange::Unchanged);
        assert_eq!(mark_read(&mut list, 3, 6), ListChange::Unknown);
        assert_eq!(mark_read(&mut list, 3, 7), ListChange::Changed(2));
        assert_eq!(list[2]["unread"], 0);
    }

    #[test]
    fn entries_keep_the_order_of_a_full_list() {
        let mut list = Vec::new();
        for room in rooms().into_iter().rev() {
            upsert(&mut list, room);
        }
        assert_eq!(list, rooms());
        let pinned = json!({"id":3,"pinned":true,"activity":20});
        assert_eq!(upsert(&mut list, pinned), (Some(2), 0));
        list.reverse();
        sort(&mut list);
        let ids: Vec<_> = list.iter().map(|room| int(&room["id"])).collect();
        assert_eq!(ids, [3, 1, 2]);
    }
}
