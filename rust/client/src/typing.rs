use crate::Command;
use icu_collator::{
    Collator, CollatorBorrowed, CollatorPreferences,
    options::{CollatorOptions, Strength},
    preferences::CollationNumericOrdering,
};
use icu_locale_core::locale;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::LazyLock,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

static NAMES: LazyLock<CollatorBorrowed<'static>> = LazyLock::new(|| {
    let mut prefs = CollatorPreferences::from(locale!("zh-CN"));
    prefs.numeric_ordering = Some(CollationNumericOrdering::True);
    let mut options = CollatorOptions::default();
    options.strength = Some(Strength::Secondary);
    Collator::try_new(prefs, options).expect("中文排序数据缺失")
});

/// 按中文拼音和数字大小比较名称，与 Qt 客户端的排序一致。
pub fn natural_compare(a: &str, b: &str) -> std::cmp::Ordering {
    NAMES.compare(a, b)
}

struct Local {
    conversation: i64,
    sent: Instant,
    edited: Instant,
}

struct Writer {
    name: String,
    expires: Instant,
}

#[derive(Default)]
pub struct Typing {
    local: Option<Local>,
    writers: BTreeMap<i64, Writer>,
}

fn notify(conversation: i64, typing: bool) -> Command {
    Command::Call(
        "set_typing",
        json!({"conversation": conversation, "typing": typing}),
    )
}

impl Typing {
    pub fn edit(&mut self, id: i64, nonempty: bool, now: Instant) -> Option<Command> {
        if id <= 0 || !nonempty {
            return self.stop();
        }
        if let Some(local) = &mut self.local
            && local.conversation == id
        {
            local.edited = now;
            if now.duration_since(local.sent) < Duration::from_secs(2) {
                return None;
            }
        }
        self.local = Some(Local {
            conversation: id,
            sent: now,
            edited: now,
        });
        Some(notify(id, true))
    }

    pub fn stop(&mut self) -> Option<Command> {
        self.local
            .take()
            .map(|local| notify(local.conversation, false))
    }

    pub fn cancel_local(&mut self) {
        self.local = None;
    }

    pub fn idle(&mut self, now: Instant) -> Option<Command> {
        if now.duration_since(self.local.as_ref()?.edited) >= Duration::from_secs(3) {
            self.stop()
        } else {
            None
        }
    }

    pub fn observe(&mut self, event: &Value, active: i64, me: i64, now: Instant) {
        if active <= 0 || event["conversation"].as_i64() != Some(active) {
            return;
        }
        let Some(user) = event["user"]
            .as_i64()
            .filter(|&user| user > 0 && user != me)
        else {
            return;
        };
        match event["typing"].as_bool() {
            Some(true) => {
                if let Some(name) = event["username"].as_str().filter(|s| !s.is_empty()) {
                    self.writers.insert(
                        user,
                        Writer {
                            name: name.into(),
                            expires: now + Duration::from_secs(5),
                        },
                    );
                }
            }
            Some(false) => {
                self.writers.remove(&user);
            }
            None => {}
        }
    }

    /// 联系人的在线快照不包含所有群成员，只清除明确离线的用户。
    pub fn update_presence(&mut self, presence: &Value) {
        if self.writers.is_empty() {
            return;
        }
        let rows = presence["users"]
            .as_array()
            .map_or(std::slice::from_ref(presence), Vec::as_slice);
        for row in rows {
            if row["online"] == false
                && let Some(user) = row["user"].as_i64()
            {
                self.writers.remove(&user);
            }
        }
    }

    pub fn retain_members(&mut self, members: &[Value]) {
        self.writers
            .retain(|&user, _| members.iter().any(|m| m["id"] == user));
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        let previous = self.writers.len();
        self.writers.retain(|_, w| w.expires > now);
        previous != self.writers.len()
    }

    pub fn status(&self, group: bool) -> Option<String> {
        if self.writers.is_empty() {
            return None;
        }
        if !group {
            return Some("正在输入…".into());
        }
        let mut names: Vec<_> = self.writers.values().map(|w| w.name.as_str()).collect();
        names.sort_by(|a, b| NAMES.compare(a, b));
        let more = if names.len() > 3 { "等人" } else { "" };
        names.truncate(3);
        const NAME_BUDGET: usize = 24;
        let limit = NAME_BUDGET / names.len();
        let mut label = String::new();
        for name in names {
            if !label.is_empty() {
                label.push('、');
            }
            let mut chars = name.graphemes(true);
            label.extend(chars.by_ref().take(limit));
            if chars.next().is_some() {
                label.push('…');
            }
        }
        Some(format!("{label}{more}正在输入…"))
    }

    pub fn is_active(&self) -> bool {
        self.local.is_some() || !self.writers.is_empty()
    }

    pub fn clear(&mut self) {
        self.local = None;
        self.writers.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(user: i64, name: &str) -> Value {
        json!({"conversation":7,"user":user,"username":name,"typing":true})
    }

    fn request(command: Option<Command>) -> Option<Value> {
        command.map(|cmd| {
            let Command::Call("set_typing", value) = cmd else {
                panic!("输入提示应当只调用 set_typing")
            };
            value
        })
    }

    #[test]
    fn typing_renews_after_two_seconds_and_stops_three_seconds_after_last_edit() {
        let mut typing = Typing::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let began = Some(json!({"conversation":7,"typing":true}));
        let stopped = Some(json!({"conversation":7,"typing":false}));
        assert!(typing.edit(7, false, start).is_none());
        assert_eq!(request(typing.edit(7, true, start)), began);
        assert!(typing.edit(7, true, at(1999)).is_none());
        assert_eq!(request(typing.edit(7, true, at(2000))), began);
        assert!(typing.edit(7, true, at(3500)).is_none());
        assert!(typing.idle(at(6499)).is_none());
        assert_eq!(request(typing.idle(at(6500))), stopped);
        assert!(!typing.is_active());
        assert!(typing.idle(at(6600)).is_none());
        assert_eq!(request(typing.edit(7, true, at(6700))), began);
        assert_eq!(request(typing.edit(7, false, at(6800))), stopped);
        assert!(typing.stop().is_none());
        assert_eq!(request(typing.edit(7, true, at(6900))), began);
        assert_eq!(request(typing.stop()), stopped);
    }

    #[test]
    fn only_remote_writers_in_the_active_conversation_appear() {
        let mut typing = Typing::default();
        let now = Instant::now();
        typing.observe(&notice(1, "自己"), 7, 1, now);
        typing.observe(&notice(2, "另一个会话"), 8, 1, now);
        typing.observe(&notice(2, ""), 7, 1, now);
        typing.observe(&notice(0, "无效用户"), 7, 1, now);
        assert!(!typing.is_active());
        typing.observe(&notice(2, "对方"), 7, 1, now);
        assert_eq!(typing.status(false).as_deref(), Some("正在输入…"));
        assert!(!typing.expire(now + Duration::from_millis(4999)));
        assert!(typing.expire(now + Duration::from_secs(5)));
        assert!(typing.status(false).is_none());
    }

    #[test]
    fn group_names_follow_qt_chinese_numeric_order() {
        let mut typing = Typing::default();
        let now = Instant::now();
        for (id, name) in [(1, "张三"), (2, "白露10"), (3, "李四"), (4, "白露2")] {
            typing.observe(&notice(id, name), 7, 5, now);
        }
        assert_eq!(
            typing.status(true).as_deref(),
            Some("白露2、白露10、李四等人正在输入…")
        );
    }

    #[test]
    fn long_names_leave_room_for_the_status_without_splitting_graphemes() {
        let mut typing = Typing::default();
        let now = Instant::now();
        let name = format!("{}👩‍💻more", "W".repeat(7));
        typing.observe(&notice(2, "a"), 7, 1, now);
        typing.observe(&notice(3, &name), 7, 1, now);
        typing.observe(&notice(4, &"z".repeat(32)), 7, 1, now);
        typing.observe(&notice(5, &"z".repeat(34)), 7, 1, now);
        assert_eq!(
            typing.status(true).as_deref(),
            Some("a、WWWWWWW👩‍💻…、zzzzzzzz…等人正在输入…")
        );
    }

    #[test]
    fn group_names_are_naturally_ordered_and_writers_leave_independently() {
        let mut typing = Typing::default();
        let now = Instant::now();
        for (user, name) in [(1, "a10"), (2, "A2"), (3, "a1"), (4, "A12")] {
            typing.observe(&notice(user, name), 7, 5, now);
        }
        assert_eq!(
            typing.status(true).as_deref(),
            Some("a1、A2、a10等人正在输入…")
        );
        typing.observe(
            &json!({"conversation":7,"user":1,"typing":false}),
            7,
            5,
            now,
        );
        assert_eq!(typing.status(true).as_deref(), Some("a1、A2、A12正在输入…"));
        typing.update_presence(
            &json!({"users":[{"user":2,"online":true},{"user":3,"online":false}]}),
        );
        assert_eq!(typing.status(true).as_deref(), Some("A2、A12正在输入…"));
        typing.observe(&notice(3, "a1"), 7, 5, now);
        typing.retain_members(&[json!({"id":2}), json!({"id":4})]);
        assert_eq!(typing.status(true).as_deref(), Some("A2、A12正在输入…"));
        typing.observe(&notice(4, "A12"), 7, 5, now + Duration::from_secs(2));
        assert_eq!(typing.status(true).as_deref(), Some("A2、A12正在输入…"));
        assert!(typing.expire(now + Duration::from_secs(5)));
        assert_eq!(typing.status(true).as_deref(), Some("A12正在输入…"));
        typing.edit(7, true, now);
        typing.clear();
        assert!(!typing.is_active());
        assert!(typing.status(true).is_none());
        assert!(typing.idle(now + Duration::from_secs(7)).is_none());
    }
}
