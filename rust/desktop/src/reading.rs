use super::*;
use iced::{
    Rectangle, Vector,
    advanced::widget::{
        self, Id, Operation,
        operation::{Outcome, Scrollable},
    },
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct Position {
    pub id: i64,
    pub offset: f32,
}

/// 滚动的目标：一条消息，以及它应当出现在列表中的位置。
#[derive(Debug, Clone, Copy)]
pub(crate) enum Aim {
    At(Position),
    Unread(i64),
    Centre(i64),
    /// 下一条未读消息。已经看得到时改为前往末尾。
    Next(i64),
}

impl Aim {
    fn id(self) -> i64 {
        match self {
            Self::At(pos) => pos.id,
            Self::Unread(id) | Self::Centre(id) | Self::Next(id) => id,
        }
    }

    fn offset(self, view: f32, height: f32) -> f32 {
        match self {
            Self::At(pos) => pos.offset,
            Self::Unread(_) | Self::Next(_) => (view / 5.).min(64.),
            Self::Centre(_) => (view - height) / 2.,
        }
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Metrics {
    conversation: i64,
    top: Option<Position>,
    last_visible: i64,
    previous: f32,
    remaining: f32,
    height: f32,
    scroll_to: Option<f32>,
    target_visible_at_end: Option<i64>,
    passed: bool,
    prefetch: bool,
}

pub(crate) fn bubble(id: i64) -> Id {
    format!("message-{id}").into()
}

struct Measure {
    messages: HashMap<Id, i64>,
    target: Option<Aim>,
    view: Option<Rectangle>,
    metrics: Metrics,
}

impl Operation<Metrics> for Measure {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Metrics>)) {
        operate(self)
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new("messages")) {
            self.view = Some(bounds);
            self.metrics.previous = translation.y;
            self.metrics.height = bounds.height;
            self.metrics.remaining = (content.height - bounds.height - translation.y).max(0.);
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        let Some(view) = self.view else { return };
        let Some(&mid) = id.and_then(|id| self.messages.get(id)) else {
            return;
        };
        let top = bounds.y - view.y - self.metrics.previous;
        let bottom = top + bounds.height;
        if let Some(target) = self.target
            && target.id() == mid
        {
            self.metrics.target_visible_at_end = (top >= self.metrics.remaining).then_some(mid);
            let offset = target.offset(view.height, bounds.height);
            self.metrics.scroll_to = Some((bounds.y - view.y - offset).max(0.));
            self.metrics.passed =
                matches!(target, Aim::Next(_)) && (0. ..view.height).contains(&top);
        }
        if top < view.height && bottom > 0. {
            self.metrics.top.get_or_insert(Position {
                id: mid,
                offset: top,
            });
            if bottom <= view.height + 0.5 {
                self.metrics.last_visible = mid;
            }
        }
    }

    fn finish(&self) -> Outcome<Metrics> {
        if self.view.is_some() {
            Outcome::Some(self.metrics)
        } else {
            Outcome::None
        }
    }
}

impl Timeline {
    pub fn measure(&self, target: Option<Aim>, prefetch: bool) -> Task<Action> {
        let messages = self
            .messages
            .iter()
            .map(|m| {
                let id = number(&m["id"]);
                (bubble(id), id)
            })
            .collect();
        widget::operate(Measure {
            messages,
            target,
            view: None,
            metrics: Metrics {
                conversation: self.id,
                prefetch,
                ..Default::default()
            },
        })
        .map(Action::Measured)
    }

    /// 服务端不能以已撤回的消息定位，改用其后最近的可用消息，恢复时仍对准原位置。
    fn around(&self) -> Option<i64> {
        let Some(pos) = self.restore else {
            return self.anchor.filter(|_| self.messages.is_empty());
        };
        self.messages
            .iter()
            .filter(|m| m["deleted"] != true)
            .map(|m| number(&m["id"]))
            .find(|&id| id >= pos.id)
            .or(Some(pos.id))
    }

    /// 定位失败后放弃目标，返回是否确有等待中的定位。
    pub fn abandon_position(&mut self) -> bool {
        let waiting = self.around().is_some();
        self.restore = None;
        if waiting {
            self.anchor = None;
        }
        waiting
    }

    pub fn latest(&self) -> Task<Action> {
        operation::snap_to_end("messages").chain(self.measure(None, false))
    }

    /// 滚动到列表中间并短暂高亮。
    pub fn jump(&mut self, id: i64) -> Task<Action> {
        self.scrolled_up = true;
        self.flash = id;
        self.measure(Some(Aim::Centre(id)), false)
    }

    pub fn flash_timer(&self) -> Subscription<Action> {
        if self.flash == 0 {
            return Subscription::none();
        }
        iced::time::every(iced::time::Duration::from_millis(1600))
            .with(self.flash)
            .map(|(id, _)| Action::FlashEnded(id))
    }
}

impl App {
    pub fn can_read(&self) -> bool {
        self.connected
            && !self.desktop.hidden()
            && self.focused
            && self.in_chat()
            && self.files.picture.is_none()
            && !self.capture.active()
            && self.sidebar_menu == SidebarMenu::Closed
            && self.timeline.menu == Menu::Closed
            && self.timeline.selected == 0
            && self.timeline.selection.is_empty()
    }

    pub fn measured(&mut self, metric: Metrics) -> Task<Action> {
        let timeline = &mut self.timeline;
        if metric.conversation != timeline.id || !self.dialogs.is_empty() {
            return Task::none();
        }
        if metric.passed {
            return self.show_latest();
        }
        if !timeline.has_newer
            && let Some(first) = timeline.first_unread
            && metric.target_visible_at_end == Some(first)
        {
            timeline.first_unread = None;
            return timeline.latest();
        }
        if let Some(y) = metric.scroll_to {
            timeline.scrolled_up = true;
            return operation::scroll_to("messages", operation::AbsoluteOffset { x: 0., y })
                .chain(timeline.measure(None, false));
        }
        timeline.top = metric.top;
        timeline.below = metric.remaining;
        timeline.height = metric.height;
        let moved_up = metric.previous < timeline.offset;
        timeline.offset = metric.previous;
        let away = metric.remaining > 12. || timeline.has_newer;
        // 停在末尾时内容变高不是读者向上滚动，应继续显示末尾。
        if away && !timeline.scrolled_up && !timeline.has_newer && !moved_up {
            return timeline.latest();
        }
        timeline.scrolled_up = away;
        if metric.prefetch && !timeline.loading {
            let edge = if timeline.has_more
                && (metric.previous == 0. || moved_up && metric.previous < metric.height)
            {
                timeline
                    .messages
                    .first()
                    .map(|m| json!({"conversation":timeline.id,"before":m["id"]}))
            } else if timeline.has_newer && !moved_up && metric.remaining < metric.height {
                timeline
                    .messages
                    .last()
                    .map(|m| json!({"conversation":timeline.id,"after":m["id"]}))
            } else {
                None
            };
            if let Some(params) = edge {
                self.timeline.loading = self.submit(Command::Call("get_messages", params));
            }
        }
        let seen = metric.last_visible;
        if seen > self.timeline.last_read
            && !self.timeline.opening
            && self.can_read()
            && self.submit(Command::Call(
                "mark_read",
                json!({"conversation":metric.conversation,"message":seen}),
            ))
        {
            self.timeline.last_read = seen;
        }
        self.load_pictures()
    }

    pub fn remember(&mut self) {
        let id = self.timeline.id;
        if self.timeline.scrolled_up
            && let Some(pos) = self.timeline.top
        {
            self.positions.insert(id, pos);
        } else {
            self.positions.remove(&id);
        }
    }

    /// 离开会话前保留已加载的内容。
    pub fn keep_timeline(&mut self) {
        const LIMIT: usize = 300;
        let current = &mut self.timeline;
        if current.messages.is_empty() || current.messages.len() > LIMIT {
            self.recent.take(current.id);
            return;
        }
        let kept = Timeline {
            id: current.id,
            messages: std::mem::take(&mut current.messages),
            markdown: std::mem::take(&mut current.markdown),
            receipts: std::mem::take(&mut current.receipts),
            has_newer: current.has_newer,
            ..Timeline::default()
        };
        self.recent.keep(kept.id, kept);
    }

    /// 在新打开的会话中先显示上次的内容，返回是否有内容可显示。
    pub fn show_recent(&mut self) -> bool {
        let id = self.timeline.id;
        let Some(kept) = self.recent.take(id) else {
            return false;
        };
        if self.timeline.anchor.is_some()
            || self
                .timeline
                .restore
                .is_some_and(|pos| !kept.messages.iter().any(|m| m["id"] == pos.id))
        {
            return false;
        }
        // 离开期间有新消息时，末尾与最新消息之间存在空缺。
        let last = kept.messages.last().map_or(0, |m| number(&m["id"]));
        let behind = number(&self.conversation()["last"]["id"]) > last;
        self.timeline = Timeline {
            id,
            messages: kept.messages,
            markdown: kept.markdown,
            receipts: kept.receipts,
            has_newer: kept.has_newer || behind,
            restore: self.timeline.restore,
            loading: true,
            opening: true,
            ..Timeline::default()
        };
        true
    }

    /// 本地保存的内容先于服务端的回复显示。
    pub fn show_stored(&mut self, room: i64, page: &Value) -> Task<Action> {
        let mut rows = items(&page["messages"]).to_vec();
        let timeline = &mut self.timeline;
        if room != timeline.id || !timeline.messages.is_empty() || rows.is_empty() {
            return Task::none();
        }
        for row in &mut rows {
            let _ = timeline.reconcile(row, &self.page_changes);
            timeline.parse(row);
        }
        let last = rows.last().map_or(0, |m| number(&m["id"]));
        timeline.messages = rows;
        timeline.receipts.merge_history(page, self.user);
        timeline.has_more = page["has_more"] == true;
        timeline.has_newer = page["has_newer"] == true;
        timeline.loading = true;
        timeline.opening = true;
        let target = timeline
            .restore
            .map(Aim::At)
            .or_else(|| timeline.anchor.map(Aim::Centre));
        self.timeline.has_newer |= number(&self.conversation()["last"]["id"]) > last;
        match target {
            Some(target) => self.timeline.measure(Some(target), false),
            None => self.timeline.latest(),
        }
    }

    pub fn load_page(&mut self) {
        let mut params = json!({"conversation":self.timeline.id});
        if let Some(mid) = self.timeline.around() {
            params["around"] = mid.into();
        } else if self.timeline.opening || self.timeline.messages.is_empty() {
            params["capture_unread"] = true.into();
        }
        self.call("get_messages", params);
    }

    /// 跳到当前会话中的一条消息，返回 None 表示需要先取它所在的一页。
    pub fn jump_in_place(&mut self, id: i64) -> Option<Task<Action>> {
        let row = find(&self.timeline.messages, id);
        if row.is_null() || row["deleted"] == true {
            if self.connected {
                return None;
            }
            self.close_dialogs();
            self.timeline.status = "重新连接后可以查看这条消息".into();
            return Some(Task::none());
        }
        self.close_dialogs();
        self.timeline.back.extend(self.timeline.top);
        Some(self.timeline.jump(id))
    }

    /// 末尾已经加载时直接滚动，否则重新取最新一页。
    pub fn show_latest(&mut self) -> Task<Action> {
        if self.timeline.has_newer || self.timeline.messages.is_empty() {
            self.go_latest();
            return Task::none();
        }
        self.timeline.back.clear();
        self.timeline.restore = None;
        self.timeline.anchor = None;
        self.timeline.scrolled_up = false;
        self.timeline.latest()
    }

    pub fn go_latest(&mut self) {
        self.positions.remove(&self.timeline.id);
        self.timeline.back.clear();
        self.timeline.restore = None;
        self.call("get_messages", json!({"conversation":self.timeline.id}));
    }
}

#[cfg(test)]
mod position_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_boundary_depends_on_the_loaded_tail_and_available_height() {
        for (remaining, has_newer, keep) in [
            (0., false, false),
            (50., false, false),
            (51., false, true),
            (0., true, true),
        ] {
            let mut app = App::default();
            app.timeline.id = 42;
            app.timeline.first_unread = Some(8);
            app.timeline.has_newer = has_newer;
            let mut op = Measure {
                messages: [(bubble(8), 8)].into(),
                target: Some(Aim::Unread(8)),
                view: Some(Rectangle {
                    height: 300.,
                    ..Default::default()
                }),
                metrics: Metrics {
                    conversation: 42,
                    previous: 10.,
                    remaining,
                    ..Default::default()
                },
            };
            op.container(
                Some(&bubble(8)),
                Rectangle {
                    y: 60.,
                    height: 40.,
                    ..Default::default()
                },
            );
            let _ = app.measured(op.metrics);
            assert_eq!(app.timeline.first_unread.is_some(), keep);
        }
    }

    #[test]
    fn failed_submission_keeps_read_and_history_requests_retryable() {
        let mut app = App {
            connected: true,
            focused: true,
            timeline: Timeline {
                id: 42,
                last_read: 7,
                has_more: true,
                messages: vec![json!({"id":8})],
                ..Default::default()
            },
            ..Default::default()
        };
        let _ = app.measured(Metrics {
            conversation: 42,
            last_visible: 8,
            prefetch: true,
            ..Default::default()
        });
        assert_eq!(app.timeline.last_read, 7);
        assert!(!app.timeline.loading);
    }

    #[test]
    fn reads_only_visible_ends_and_restores_a_clipped_first_bubble() {
        let mut op = Measure {
            messages: (1..=3).map(|id| (bubble(id), id)).collect(),
            view: Some(Rectangle {
                x: 0.,
                y: 130.,
                width: 500.,
                height: 220.,
            }),
            metrics: Metrics {
                previous: 40.,
                ..Default::default()
            },
            target: Some(Aim::At(Position {
                id: 2,
                offset: -18.,
            })),
        };
        for (mid, y, height) in [(1, 135., 65.), (2, 220., 135.), (3, 370., 70.)] {
            op.container(
                Some(&bubble(mid)),
                Rectangle {
                    x: 0.,
                    y,
                    width: 400.,
                    height,
                },
            )
        }
        assert_eq!(op.metrics.top.unwrap().offset, -35.);
        assert_eq!(op.metrics.last_visible, 2);
        assert_eq!(op.metrics.scroll_to, Some(108.));
    }
}
