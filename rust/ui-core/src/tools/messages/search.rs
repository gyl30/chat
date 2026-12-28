use super::*;
use chrono::{Local, NaiveDate, TimeZone};

fn day(input: &str, end: bool) -> Result<i64, &'static str> {
    let mut date = NaiveDate::parse_from_str(input, "%Y-%m-%d")
        .map_err(|_| "请填写有效的日期，格式为 YYYY-MM-DD")?;
    if end {
        date = date.succ_opt().ok_or("日期超出范围")?;
    }
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .map(|v| v.timestamp_millis())
        .ok_or("本地日期无效")
}

fn query_params(query: &str) -> Result<Value, &'static str> {
    let query = query.trim();
    if query.len() > 1024 || query.contains('\0') {
        return Err("关键词无效或超过 1024 字节");
    }
    Ok(if query.is_empty() {
        json!({})
    } else {
        json!({"query":query})
    })
}

#[derive(Clone, Copy)]
struct Filters {
    query: usize,
    sender: usize,
    since: usize,
    until: usize,
    category: usize,
}

impl Filters {
    fn params(
        self,
        f: &[String],
        me: i64,
        room: Option<i64>,
        mentions: bool,
    ) -> Result<Value, &'static str> {
        let mut params = query_params(&f[self.query])?;
        if let Some(room) = room {
            params["conversation"] = room.into();
        }
        if mentions {
            params["mentions_me"] = true.into();
        }
        let sender = f[self.sender].trim();
        if !sender.is_empty() {
            let id = if sender == "我" {
                me
            } else {
                sender
                    .parse::<i64>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("请填写有效的发送人编号或“我”")?
            };
            params["sender"] = id.into();
        }
        match f[self.category].trim() {
            "" | "全部" => {}
            "图片" => params["category"] = "images".into(),
            "文件" => params["category"] = "files".into(),
            "链接" => params["category"] = "links".into(),
            _ => return Err("消息类型可填图片、文件、链接，留空搜索全部"),
        }
        for (index, key) in [(self.since, "start"), (self.until, "end")] {
            let s = f[index].trim();
            if !s.is_empty() {
                params[key] = day(s, key == "end")?.into();
            }
        }
        if params["start"]
            .as_i64()
            .zip(params["end"].as_i64())
            .is_some_and(|(s, e)| s >= e)
        {
            return Err("结束日期不能早于开始日期");
        }
        if params == json!({}) {
            return Err("请输入关键词或选择筛选条件");
        }
        Ok(params)
    }
}

pub(super) fn form(c: &mut Chat, scope: Option<(i64, String)>) {
    let mut p = Page::new("搜索消息");
    if let Some((_, title)) = &scope {
        p.note("搜索范围", title);
    }
    let filters = Filters {
        query: p.field("关键词", ""),
        sender: p.field("发送人（选填用户编号或“我”）", ""),
        category: p.field("类型（选填图片、文件或链接）", ""),
        since: p.field("开始日期（选填 YYYY-MM-DD）", ""),
        until: p.field("结束日期（选填 YYYY-MM-DD）", ""),
    };
    let mut search = |label: &str, room: Option<i64>, mentions: bool| {
        p.button(label, "", move |c, f| {
            match filters.params(f, c.state.user, room, mentions) {
                Ok(params) => results(c, params, false),
                Err(err) => c.tool_error(err),
            }
        });
    };
    if let Some((id, _)) = scope {
        search("搜索此会话", Some(id), false);
        search("仅搜索此会话中提及我的消息", Some(id), true);
    } else {
        search("搜索全部会话", None, false);
        search("搜索提及我的消息", None, true);
        if c.state.active > 0 {
            search("搜索当前会话", Some(c.state.active), false);
            search("仅搜索当前会话中提及我的消息", Some(c.state.active), true);
        }
        p.button("选择其他会话", "", |c, _| {
            c.tool_request("message_search_scopes", json!({}), |c, r| {
                let mut p = Page::new("搜索范围");
                for item in list(&r) {
                    let id = number(&item["id"]);
                    let name = text(&item["name"]).to_owned();
                    p.button(name.clone(), "", move |c, _| {
                        form(c, Some((id, name.clone())))
                    });
                }
                if list(&r).is_empty() {
                    p.note("暂无会话", "");
                }
                c.show_tool(p);
            });
        });
    }
    c.show_tool(p);
}

pub(super) fn results(c: &mut Chat, params: Value, saved: bool) {
    let (method, field, title) = if saved {
        ("list_message_bookmarks", "bookmarks", "我的收藏")
    } else {
        ("search_all_messages", "messages", "搜索结果")
    };
    c.tool_request(method, params.clone(), move |c, r| {
        let mut p = Page::new(title);
        if saved {
            let keyword = p.field("收藏关键词", text(&params["query"]));
            p.button("搜索收藏", "留空查看全部", move |c, f| match query_params(
                &f[keyword],
            ) {
                Err(e) => c.tool_error(e),
                Ok(params) => results(c, params, true),
            });
        }
        let hits = list(&r[field]);
        if hits.is_empty() {
            p.note("暂无结果", "");
        }
        for row in hits {
            let hit = if saved { &row["source"] } else { row };
            if hit.is_null() {
                p.note("原消息已不可用", date(&row["created_at"]));
            } else {
                let target = Target {
                    room: number(&hit["conversation"]),
                    id: number(&hit["id"]),
                };
                let label = format!(
                    "{} · {} · {}",
                    text(&hit["title"]),
                    author(hit),
                    date(&hit["timestamp"])
                );
                p.button(label, text(&hit["snippet"]), move |c, _| target.open(c));
                p.button("定位原消息", "", move |c, _| target.locate(c));
            }
            if saved {
                bookmark_button(&mut p, number(&row["message"]), true);
            }
        }
        let before = number(&r["next_before"]);
        let old = params["before"].as_i64();
        if before > 0 && old.is_none_or(|n| before < n) {
            let mut next = params;
            next["before"] = before.into();
            p.button("下一页", "", move |c, _| results(c, next.clone(), saved));
        }
        show_page(c, p, saved && c.state.tools.title == title || old.is_some());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_dates_include_last_day_and_bookmarks_only_use_query() {
        let filters = Filters {
            query: 0,
            sender: 1,
            category: 2,
            since: 3,
            until: 4,
        };
        let mut f = [" 资料 ", "我", "文件", "2026-12-31", "2026-12-31"].map(String::from);
        assert_eq!(
            filters.params(&f, 7, Some(3), true),
            Ok(json!({
                "conversation":3,"sender":7,"query":"资料","category":"files","mentions_me":true,
                "start":day("2026-12-31",false).unwrap(),"end":day("2027-01-01",false).unwrap()
            }))
        );
        assert_eq!(query_params(&f[0]), Ok(json!({"query":"资料"})));
        f[4] = "2026-12-30".into();
        assert!(filters.params(&f, 7, None, false).is_err());
        assert!(day("2026-02-29", false).is_err());
    }
}
