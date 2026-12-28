use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Activity {
    pub poll: Option<Arc<Value>>,
    pub reactions: Option<Arc<Reactions>>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Reactions {
    revision: i64,
    pub summary: String,
    pub mine: String,
}

impl Activity {
    pub fn parse(row: &Value, user: i64) -> Self {
        let summary = if row["summary"].is_object() {
            &row["summary"]
        } else {
            &row["poll"]
        };
        let poll = summary.is_object().then(|| Arc::new(summary.clone()));
        let revision = row["reaction_revision"].as_i64().unwrap_or_default();
        let reactions = row["reactions"]
            .as_array()
            .filter(|items| revision > 0 || !items.is_empty())
            .map(|items| {
                let mut mine = String::new();
                let mut counts = Vec::new();
                for item in items {
                    let (Some(emoji), Some(users)) =
                        (item["emoji"].as_str(), item["users"].as_array())
                    else {
                        continue;
                    };
                    if users.iter().any(|u| *u == user) {
                        mine = emoji.into();
                    }
                    counts.push(format!("{emoji} {}", users.len()));
                }
                Arc::new(Reactions {
                    revision,
                    summary: counts.join("　"),
                    mine,
                })
            });
        Self { poll, reactions }
    }

    pub fn merge(&mut self, other: &Self) -> bool {
        let mut changed = false;
        if let Some(summary) = &other.poll
            && self
                .poll
                .as_ref()
                .is_none_or(|old| old["revision"].as_i64() < summary["revision"].as_i64())
        {
            self.poll = Some(summary.clone());
            changed = true;
        }
        if let Some(reactions) = &other.reactions
            && self
                .reactions
                .as_ref()
                .is_none_or(|old| old.revision < reactions.revision)
        {
            self.reactions = Some(reactions.clone());
            changed = true;
        }
        changed
    }

    pub fn poll_status(&self) -> String {
        self.poll.as_ref().map_or_else(String::new, |s| {
            let status = if s["closed"] == true {
                "已结束"
            } else {
                "投票"
            };
            format!(
                "{status} · {} 人参与",
                s["participants"].as_i64().unwrap_or_default()
            )
        })
    }
}

impl Message {
    pub fn stamp(&self) -> std::borrow::Cow<'_, str> {
        if self.activity.is_empty() {
            self.time.as_str().into()
        } else if self.time.is_empty() {
            self.activity.as_str().into()
        } else {
            format!("{}  {}", self.activity, self.time).into()
        }
    }

    pub(crate) fn merge_activity(&mut self, other: &Activity) {
        if self.revision == chat_client::MessageRevision::Deleted || !self.interactions.merge(other)
        {
            return;
        }
        self.activity = self.interactions.poll_status();
        if let Some(r) = &self.interactions.reactions
            && !r.summary.is_empty()
        {
            if !self.activity.is_empty() {
                self.activity.push('　');
            }
            self.activity.push_str(&r.summary);
        }
    }
}
