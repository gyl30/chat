//! 投票、合并聊天记录、共享内容、收藏和转发。
pub(super) mod card;

use super::*;

#[derive(Default)]
pub(super) struct Records {
    /// 正在等待服务器答复的投票消息。
    pub voting: BTreeSet<i64>,
    /// 点开了答案解析的测验。
    pub explained: i64,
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
    /// 在提示框中显示答案解析，鼠标离开后还原。
    Explain(i64, bool),
    /// 打开投票结果或合并的聊天记录。
    Open(i64),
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
            RecordAction::Voted(room, message, result) => self.voted(room, message, result),
            RecordAction::Explain(message, shown) => {
                self.records.explained = if shown { message } else { 0 };
            }
            RecordAction::Open(message) => self.open_record(message),
        }
        Task::none()
    }

    pub(super) fn open_record(&mut self, message: i64) {
        let room = self.timeline.id;
        match string(&find(&self.timeline.messages, message)["content"]) {
            "bundle" => self.call(
                "get_forwarded_messages",
                json!({"conversation":room,"message":message}),
            ),
            "poll" => self.load_voters(json!({"conversation":room,"message":message,"choice":1})),
            _ => {}
        }
    }
}
