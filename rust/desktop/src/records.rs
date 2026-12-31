//! 投票、合并聊天记录、共享内容、收藏和转发。
pub(super) mod card;
pub(super) mod form;
mod locate;
pub(super) mod results;

use super::*;
use form::FormAction;
use results::ResultsAction;

#[derive(Default)]
pub(super) struct Records {
    /// 正在等待服务器答复的投票消息。
    pub voting: BTreeSet<i64>,
    pub form: form::PollForm,
    pub results: Option<results::Results>,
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
        }
        Task::none()
    }

    pub(super) fn open_record(&mut self, message: i64) -> Task<Action> {
        let room = self.timeline.id;
        match string(&find(&self.timeline.messages, message)["content"]) {
            "bundle" => self.call(
                "get_forwarded_messages",
                json!({"conversation":room,"message":message}),
            ),
            "poll" => return self.open_results(message),
            _ => {}
        }
        Task::none()
    }

    /// 打开本模块的弹窗。
    pub(super) fn show_record(&mut self, dialog: Dialog) -> Task<Action> {
        match dialog {
            Dialog::Poll => self.open_poll_form(),
            _ => Task::none(),
        }
    }

    /// 关闭弹窗前的确认，返回 false 表示暂不关闭。
    pub(super) fn may_close(&mut self) -> bool {
        self.dialog() != Some(&Dialog::Poll) || self.may_leave_poll()
    }

    /// 收到服务器事件后，让记录与当前会话保持一致。
    pub(super) fn sync_records(&mut self) {
        self.sync_ballots();
        self.sync_results();
    }
}
