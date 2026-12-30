//! 会话中的一页消息。先从本地副本取，只向服务端索取变化和本地没有的部分。
use super::*;
use crate::store::Window;

enum Kind {
    /// 从本地游标起的变化。
    Changes { since: i64 },
    /// 本地范围之前的一页。
    Older { before: i64 },
    /// 本地范围之外的一页，不保存。
    Apart,
    /// 首条未读消息不在本地范围内，读取它周围的一页。
    Unread(i64),
}

pub(super) struct Load {
    conversation: i64,
    kind: Kind,
    /// 界面的请求，后台刷新时为空。
    call: Option<(u64, Value)>,
    /// 首次读取期间到达的变化可能不在回复里，也还没有游标可保存它们。
    /// 较早的一页则可能缺少已随游标越过的变化。
    overtaken: bool,
}

fn window(params: &Value) -> (i64, Window) {
    let id = |key: &str| params[key].as_i64();
    let window = if let Some(anchor) = id("around") {
        Window::Around(anchor)
    } else if let Some(before) = id("before") {
        Window::Before(before)
    } else if let Some(after) = id("after") {
        Window::After(after)
    } else {
        Window::Latest
    };
    (id("conversation").unwrap_or_default(), window)
}

impl Session<'_> {
    async fn settle_page(&mut self, ticket: u64, params: Value, result: Value) -> Result<()> {
        let method = "get_messages";
        self.settle(
            method,
            ticket,
            Event::Reply {
                method,
                params,
                result,
            },
        )
        .await
    }

    async fn fetch(
        &mut self,
        wire: &mut Wire,
        conversation: i64,
        kind: Kind,
        params: &Value,
        call: Option<(u64, Value)>,
    ) -> Result<()> {
        let load = Load {
            conversation,
            kind,
            call,
            overtaken: false,
        };
        self.start(wire, "get_messages", params, Waiting::Page(load))
            .await
    }

    async fn fetch_changes(
        &mut self,
        wire: &mut Wire,
        conversation: i64,
        call: Option<(u64, Value)>,
    ) -> Result<()> {
        let since = self.store.history(conversation)?.revision;
        let mut params = json!({"conversation":conversation,"since":since});
        if let Some((_, call)) = &call
            && call["capture_unread"] == true
        {
            params["capture_unread"] = true.into();
        }
        self.fetch(wire, conversation, Kind::Changes { since }, &params, call)
            .await
    }

    pub(super) async fn open_page(&mut self, wire: &mut Wire, params: Value) -> Result<()> {
        let ticket = self.reserve("get_messages");
        let (room, window) = window(&params);
        let kind = match window {
            Window::Latest => {
                if let Some(result) = self.store.page(room, window)? {
                    self.emit(Event::StoredPage {
                        conversation: room,
                        result,
                    })
                    .await?;
                }
                return self.fetch_changes(wire, room, Some((ticket, params))).await;
            }
            Window::Around(_) => {
                if let Some(result) = self.store.page(room, window)? {
                    self.emit(Event::StoredPage {
                        conversation: room,
                        result,
                    })
                    .await?;
                    return self.fetch_changes(wire, room, Some((ticket, params))).await;
                }
                if !self.link.fresh.contains(&room) {
                    self.link.refreshes.push_back(room);
                }
                Kind::Apart
            }
            Window::Before(before) => {
                // 尚未补齐时，本地范围中间可能缺少断线期间的消息。
                if self.link.fresh.contains(&room)
                    && let Some(page) = self.store.page(room, window)?
                {
                    return self.settle_page(ticket, params, page).await;
                }
                Kind::Older { before }
            }
            Window::After(_) => {
                // 尚未补齐时，本地末尾之后可能还有消息。
                if self.link.fresh.contains(&room)
                    && let Some(page) = self.store.page(room, window)?
                {
                    return self.settle_page(ticket, params, page).await;
                }
                Kind::Apart
            }
        };
        let request = params.clone();
        self.fetch(wire, room, kind, &request, Some((ticket, params)))
            .await?;
        self.refresh_next(wire).await
    }

    /// 没有连接时只能显示本地保存的部分。
    pub(super) async fn stored_page(&mut self, params: Value) -> Result<()> {
        let method = "get_messages";
        let (room, window) = window(&params);
        let event = match self.store.page(room, window)? {
            Some(result) => Event::Reply {
                method,
                params,
                result,
            },
            None => Event::CallFailed {
                method,
                reason: "网络断开，恢复连接后再试".into(),
            },
        };
        self.emit(event).await
    }

    pub(super) async fn page_loaded(
        &mut self,
        wire: &mut Wire,
        load: Load,
        result: Result<Value>,
    ) -> Result<()> {
        let Load {
            conversation: room,
            kind,
            call,
            overtaken,
        } = load;
        let mut page = match result {
            Ok(page) => page,
            Err(Error::Rejected(reason)) => {
                let Some((ticket, params)) = call else {
                    return self.refresh_next(wire).await;
                };
                // 未读位置可能刚被撤回，最新消息已在本地。
                if matches!(kind, Kind::Unread(_))
                    && let Some(page) = self.store.page(room, Window::Latest)?
                {
                    return self.settle_page(ticket, params, page).await;
                }
                let method = "get_messages";
                return self
                    .settle(method, ticket, Event::CallFailed { method, reason })
                    .await;
            }
            Err(e) => return Err(e),
        };
        match kind {
            Kind::Changes { since } => {
                if !self.store.save_changes(room, since, &page)? || overtaken {
                    return self.fetch_changes(wire, room, call).await;
                }
                self.link.fresh.insert(room);
                self.overtake(room, |kind| matches!(kind, Kind::Older { .. }));
                let Some((ticket, params)) = call else {
                    return self.refresh_next(wire).await;
                };
                return self.show_changes(wire, room, ticket, params, page).await;
            }
            Kind::Older { before } => {
                if !overtaken
                    && self.store.save_older(room, before, &page)?
                    && let Some(stored) = self.store.page(room, Window::Before(before))?
                {
                    page = stored;
                }
            }
            Kind::Unread(first) => page["first_unread"] = first.into(),
            Kind::Apart => {}
        }
        match call {
            Some((ticket, params)) => self.settle_page(ticket, params, page).await,
            None => Ok(()),
        }
    }

    /// 变化已写入本地，从中取出界面请求的一页。
    async fn show_changes(
        &mut self,
        wire: &mut Wire,
        room: i64,
        ticket: u64,
        params: Value,
        mut changes: Value,
    ) -> Result<()> {
        let around = params["around"].as_i64();
        let unread = changes["first_unread"].as_i64();
        let window = around.or(unread).map_or(Window::Latest, Window::Around);
        if let Some(mut page) = self.store.page(room, window)? {
            for key in ["first_unread", "hidden"] {
                page[key] = changes[key].take();
            }
            return self.settle_page(ticket, params, page).await;
        }
        let (kind, anchor) = match (around, unread) {
            (Some(anchor), _) => (Kind::Apart, anchor),
            (None, Some(first)) => (Kind::Unread(first), first),
            (None, None) => return self.settle_page(ticket, params, changes).await,
        };
        if let Some(result) = self.store.page(room, Window::Latest)? {
            self.emit(Event::StoredPage {
                conversation: room,
                result,
            })
            .await?;
        }
        let request = json!({"conversation":room,"around":anchor});
        self.fetch(wire, room, kind, &request, Some((ticket, params)))
            .await
    }

    /// 实时变化赶在首次读取的回复之前到达。
    pub(super) fn overtake_first(&mut self, room: i64) {
        self.overtake(room, |kind| matches!(kind, Kind::Changes { since: 0 }));
    }

    fn overtake(&mut self, room: i64, affected: impl Fn(&Kind) -> bool) {
        for waiting in self.link.waiting.values_mut() {
            if let Waiting::Page(load) = waiting
                && load.conversation == room
                && affected(&load.kind)
            {
                load.overtaken = true;
            }
        }
    }

    /// 依次在后台补齐最近的会话，每次一个。
    pub(super) async fn refresh_next(&mut self, wire: &mut Wire) -> Result<()> {
        let running = self
            .link
            .waiting
            .values()
            .any(|w| matches!(w, Waiting::Page(load) if load.call.is_none()));
        if running {
            return Ok(());
        }
        while let Some(room) = self.link.refreshes.pop_front() {
            if !self.link.fresh.contains(&room) && self.store.history(room)?.revision > 0 {
                return self.fetch_changes(wire, room, None).await;
            }
        }
        Ok(())
    }
}
