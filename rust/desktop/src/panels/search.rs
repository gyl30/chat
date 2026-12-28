use super::*;
use chrono::{Local, NaiveDate, TimeZone};
use iced::widget::column;
use iced::widget::{checkbox, pick_list};
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choice(i64, String);

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}

#[derive(Default)]
pub(crate) struct Search {
    pub scope: Option<i64>,
    pub current: Option<usize>,
    sender: Option<i64>,
    category: Option<&'static str>,
    mentions: bool,
    pub since: String,
    pub until: String,
    pub scopes: Vec<Value>,
    pub previous: Value,
    pub previous_saved: Value,
}

#[derive(Clone, Debug)]
pub(crate) enum Filter {
    Category(Option<&'static str>),
    Scope(Choice),
    Sender(Choice),
    Mention(bool),
    Run,
    Reset,
}

fn day_boundary(date: &str, inclusive_end: bool) -> Result<i64, &'static str> {
    let mut day = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map_err(|_| "日期格式应为 YYYY-MM-DD")?;
    if inclusive_end {
        day = day.succ_opt().ok_or("日期超出范围")?;
    }
    Local
        .from_local_datetime(&day.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|d| d.timestamp_millis())
        .ok_or("本地日期无效")
}

impl Search {
    pub fn new(scope: Option<i64>) -> Self {
        Self {
            scope,
            ..Default::default()
        }
    }

    fn params(&self, query: &str, saved: bool) -> Result<Value, &'static str> {
        let mut p = json!({});
        if !query.is_empty() {
            p["query"] = query.into()
        }
        if saved {
            return Ok(p);
        }
        if let Some(value) = self.scope {
            p["conversation"] = value.into()
        }
        if let Some(value) = self.sender {
            p["sender"] = value.into()
        }
        if let Some(value) = self.category {
            p["category"] = value.into()
        }
        if self.mentions {
            p["mentions_me"] = true.into()
        }
        if !self.since.trim().is_empty() {
            p["start"] = day_boundary(&self.since, false)?.into()
        }
        if !self.until.trim().is_empty() {
            p["end"] = day_boundary(&self.until, true)?.into()
        }
        if matches!((p["start"].as_i64(),p["end"].as_i64()),(Some(a),Some(b)) if a>=b) {
            return Err("结束日期不能早于开始日期");
        }
        if p == json!({}) {
            return Err("输入关键词或选择一项筛选条件");
        }
        Ok(p)
    }
}

impl App {
    pub(crate) fn reload_bookmarks(&mut self) {
        let mut params = json!({});
        if let Some(query) = self.search.previous_saved["query"].as_str() {
            params["query"] = query.into();
        }
        self.call("list_message_bookmarks", params);
    }

    pub(crate) fn refine(&mut self, filter: Filter) {
        let saved = self.page == Page::Bookmarks;
        let search = &mut self.search;
        search.current = None;
        match filter {
            Filter::Category(category) => search.category = category,
            Filter::Scope(Choice(id, _)) => {
                search.scope = (id > 0).then_some(id);
                search.sender = None;
                self.data.members.clear();
                if self.access(id).has_members() {
                    self.call("get_members", json!({"conversation":id}));
                }
            }
            Filter::Sender(Choice(id, _)) => search.sender = (id > 0).then_some(id),
            Filter::Mention(mentions) => search.mentions = mentions,
            Filter::Run => match search.params(&self.form.search, saved) {
                Ok(p) => {
                    self.info.clear();
                    self.call(
                        if saved {
                            "list_message_bookmarks"
                        } else {
                            "search_all_messages"
                        },
                        p,
                    )
                }
                Err(e) => self.info = e.into(),
            },
            Filter::Reset => {
                self.form.search.clear();
                *search = Search {
                    scopes: std::mem::take(&mut search.scopes),
                    ..Default::default()
                };
                self.next_search = None;
                self.hits.clear();
            }
        }
    }

    pub(crate) fn next_hit(&mut self, reverse: bool) -> Task<Action> {
        let n = self.hits.len();
        if n == 0 || self.page != Page::Search {
            return Task::none();
        }
        let idx = match self.search.current {
            Some(i) if reverse => (i + n - 1) % n,
            Some(i) => (i + 1) % n,
            None if reverse => n - 1,
            None => 0,
        };
        self.search.current = Some(idx);
        operation::snap_to(
            "panels",
            iced::widget::scrollable::RelativeOffset {
                x: 0.,
                y: idx as f32 / n.saturating_sub(1).max(1) as f32,
            },
        )
    }

    pub(crate) fn locate_hit(&mut self) -> Task<Action> {
        if let Some(hit) = self.search.current.and_then(|idx| self.hits.get(idx)) {
            return self.open(number(&hit["conversation"]), Some(number(&hit["id"])));
        }
        Task::none()
    }

    pub(super) fn search(&self, saved: bool) -> Ui<'_> {
        let search = &self.search;
        let (method, mut params) = if saved {
            ("list_message_bookmarks", search.previous_saved.clone())
        } else {
            ("search_all_messages", search.previous.clone())
        };
        let action = Action::Refine(Filter::Run);
        let mut list = column![
            row![
                input("输入关键词", &self.form.search, Field::Search)
                    .id("search")
                    .on_submit(if !saved && search.current.is_some() {
                        Action::LocateHit
                    } else {
                        action.clone()
                    }),
                btn("搜索", action)
            ]
            .spacing(10)
            .align_y(Center)
        ]
        .spacing(12);
        if !saved {
            let mut scopes = vec![Choice(0, "全部会话".into())];
            scopes.extend(
                search
                    .scopes
                    .iter()
                    .map(|value| Choice(number(&value["id"]), clip(string(&value["name"]), 14))),
            );
            let selected = scopes
                .iter()
                .find(|item| Some(item.0) == search.scope)
                .cloned();
            let mut senders = vec![
                Choice(0, "全部发送人".into()),
                Choice(self.user, "我".into()),
            ];
            for user in self
                .data
                .members
                .iter()
                .chain(items(&self.data.contacts["users"]))
            {
                let id = number(&user["id"]);
                if !senders.iter().any(|x| x.0 == id) {
                    senders.push(Choice(id, clip(name(user), 12)));
                }
            }
            let sender = senders
                .iter()
                .find(|item| Some(item.0) == search.sender)
                .cloned();
            let mut categories = row![].spacing(6).align_y(Center);
            for (label, value) in [
                ("全部", None),
                ("图片", Some("images")),
                ("文件", Some("files")),
                ("链接", Some("links")),
            ] {
                let action = Action::Refine(Filter::Category(value));
                categories = categories.push(if search.category == value {
                    btn(label, action)
                } else {
                    link(label, action)
                });
            }
            list = list
                .push(
                    row![
                        pick_list(scopes, selected, |v| Action::Refine(Filter::Scope(v)))
                            .placeholder("全部会话")
                            .width(Fill)
                            .text_size(15),
                        pick_list(senders, sender, |v| Action::Refine(Filter::Sender(v)))
                            .placeholder("全部发送人")
                            .width(Fill)
                            .text_size(15),
                        checkbox(search.mentions)
                            .label("提及我")
                            .on_toggle(|v| Action::Refine(Filter::Mention(v))),
                    ]
                    .spacing(10)
                    .align_y(Center),
                )
                .push(
                    row![
                        input("起始日期 YYYY-MM-DD", &search.since, Field::StartDate),
                        hint("至"),
                        input("结束日期 YYYY-MM-DD", &search.until, Field::EndDate),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .push(
                    categories
                        .push(space::horizontal())
                        .push(link("重置条件", Action::Refine(Filter::Reset))),
                );
        }
        let hits = if saved { &self.bookmarks } else { &self.hits };
        if hits.is_empty() {
            list = list.push(hint("暂无结果"))
        }
        for (idx, entry) in hits.iter().enumerate() {
            let hit = if saved { &entry["source"] } else { entry };
            let mut line = row![].align_y(Center).spacing(6);
            if hit.is_null() {
                line = line.push(hint("原消息已不可用")).push(space::horizontal())
            } else {
                line = line
                    .push(
                        column![
                            hint(format!(
                                "{}　{}　{}",
                                string(&hit["title"]),
                                string(&hit["username"]),
                                date(&hit["timestamp"], "%m/%d %H:%M")
                            )),
                            text(string(&hit["snippet"])).size(15)
                        ]
                        .spacing(6)
                        .width(Fill),
                    )
                    .push(link(
                        "定位",
                        Action::Open(number(&hit["conversation"]), Some(number(&hit["id"]))),
                    ));
            }
            if saved {
                line = line.push(rpc(
                    "取消收藏",
                    "set_message_bookmark",
                    json!({"message":entry["message"],"bookmarked":false}),
                ))
            }
            if !saved && search.current == Some(idx) {
                list = list.push(
                    container(line)
                        .padding(16)
                        .width(Fill)
                        .style(|theme| panel(active_bg(theme), 12.)),
                );
            } else {
                list = list.push(card(line));
            }
        }
        if let Some(next) = if saved {
            self.next_bookmark
        } else {
            self.next_search
        } {
            params["before"] = next.into();
            list = list.push(rpc("加载更多", method, params));
        }
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_filters_use_inclusive_dates_and_isolate_bookmarks() {
        let s = Search {
            category: Some("files"),
            sender: Some(7),
            since: "2026-12-31".into(),
            until: "2026-12-31".into(),
            mentions: true,
            ..Search::new(Some(3))
        };
        assert_eq!(
            s.params("资料", false).unwrap(),
            json!({
                "conversation":3, "sender":7, "category":"files","query":"资料","mentions_me":true,
                "start":day_boundary("2026-12-31",false).unwrap(),
                "end":day_boundary("2027-01-01",false).unwrap()
            })
        );
        assert_eq!(s.params("资料", true).unwrap(), json!({"query":"资料"}));
    }

    #[test]
    fn invalid_ranges_and_empty_filters_are_rejected() {
        assert!(Search::default().params("", false).is_err());
        for end in ["2026-02-30", "2025-12-31"] {
            let s = Search {
                since: "2026-01-01".into(),
                until: end.into(),
                ..Default::default()
            };
            assert!(s.params("", false).is_err());
        }
    }
}
