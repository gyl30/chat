//! 投票、合并聊天记录、共享内容、收藏和转发。
pub(super) mod bookmarks;
pub(super) mod bundle;
pub(super) mod card;
pub(super) mod form;
pub(super) mod forward;
mod locate;
pub(super) mod results;
pub(super) mod shared;
pub(super) mod topic;

use super::*;
use crate::view::Ui;
use bookmarks::BookmarkAction;
use bundle::BundleAction;
use form::FormAction;
use forward::ForwardAction;
use results::ResultsAction;
use shared::SharedAction;

/// Qt 布局的默认留白和间距。
const MARGIN: f32 = 9.;
const GAP: f32 = 6.;

#[derive(Default)]
pub(super) struct Records {
    /// 正在等待服务器答复的投票消息。
    pub voting: BTreeSet<i64>,
    pub form: form::PollForm,
    pub results: Option<results::Results>,
    pub bookmarks: bookmarks::Bookmarks,
    pub forward: forward::Forward,
    pub bundle: bundle::Bundle,
    pub shared: shared::Shared,
    pub topic: topic::Topic,
}

#[derive(Clone, Debug)]
pub(super) enum RecordAction {
    /// 点选一个选项：单选立即投票，多选先在本地勾选。
    Choose(i64, i64),
    /// 提交多选投票。
    Submit(i64),
    Retract(i64),
    /// 询问后结束投票。
    Finish(i64),
    Close(i64),
    Voted(i64, i64, Result<Value, String>),
    /// 打开投票结果或合并的聊天记录。
    Open(i64),
    Form(FormAction),
    Results(ResultsAction),
    Bookmarks(BookmarkAction),
    Forward(ForwardAction),
    Bundle(BundleAction),
    Shared(SharedAction),
    Topic(topic::TopicAction),
}

impl App {
    pub(super) fn record_update(&mut self, action: RecordAction) -> Task<Action> {
        match action {
            RecordAction::Choose(message, position) => return self.choose(message, position),
            RecordAction::Submit(message) => {
                let marked = self.timeline.votes.get(&message).copied();
                return self.cast(message, marked.unwrap_or_default());
            }
            RecordAction::Retract(message) => return self.retract(message),
            RecordAction::Finish(message) => {
                self.push_dialog(Dialog::Confirm(Confirm::new(
                    "结束投票",
                    "结束后将保留结果，成员无法继续投票或改票。",
                    "结束投票",
                    Action::Record(RecordAction::Close(message)),
                )));
            }
            RecordAction::Close(message) => return self.close_poll(message),
            RecordAction::Voted(room, message, result) => return self.voted(room, message, result),
            RecordAction::Open(message) => return self.open_record(message),
            RecordAction::Form(action) => return self.form_update(action),
            RecordAction::Results(action) => return self.results_update(action),
            RecordAction::Bookmarks(action) => return self.bookmarks_update(action),
            RecordAction::Forward(action) => return self.forward_update(action),
            RecordAction::Bundle(action) => return self.bundle_update(action),
            RecordAction::Topic(action) => return self.topic_update(action),
            RecordAction::Shared(action) => return self.shared_update(action),
        }
        Task::none()
    }

    pub(super) fn open_record(&mut self, message: i64) -> Task<Action> {
        match string(&find(&self.timeline.messages, message)["content"]) {
            "bundle" => self.open_bundle(message),
            "poll" => self.open_results(message),
            _ => Task::none(),
        }
    }

    /// 打开本模块的弹窗，其他弹窗返回 None。
    pub(super) fn show_record(&mut self, dialog: &Dialog) -> Option<Task<Action>> {
        Some(match dialog {
            Dialog::Topic(anchor) => self.open_topic(*anchor),
            Dialog::Poll => self.open_poll_form(),
            Dialog::Bookmarks => self.open_bookmarks(),
            Dialog::Forward(messages) => self.open_forward(messages.clone()),
            Dialog::Shared(room, category) => self.open_shared(*room, *category),
            _ => return None,
        })
    }

    pub(super) fn record_view(&self, dialog: &Dialog) -> Option<Ui<'_>> {
        Some(match dialog {
            Dialog::Topic(_) => self.topic_view(),
            Dialog::Poll => self.poll_form(),
            Dialog::Bookmarks => self.bookmarks_view(),
            Dialog::Forward(_) => self.forward_view(),
            Dialog::Bundle => self.bundle_view(),
            Dialog::Shared(..) => self.shared_view(),
            _ => return None,
        })
    }

    /// 关闭弹窗前的确认，返回 false 表示暂不关闭。
    pub(super) fn may_close(&mut self) -> bool {
        self.dialog() != Some(&Dialog::Poll) || self.may_leave_poll()
    }

    /// 收到服务器事件后更新打开着的记录。
    pub(super) fn record_event(&mut self, event: &Event) -> Task<Action> {
        self.sync_ballots();
        self.sync_results();
        match event {
            Event::Notification(method, params) => {
                self.bundle_changed(method, params);
                self.topic_changed(method, params);
                Task::batch([
                    self.shared_changed(method, params),
                    self.bookmarks_changed(method, params),
                ])
            }
            Event::Offline => {
                for dialog in [Dialog::Bookmarks, Dialog::Bundle] {
                    if self.dialogs.contains(&dialog) {
                        self.remove_dialog(&dialog);
                    }
                }
                self.close_shared();
                self.close_topic();
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
