//! 选择消息时的标题栏，以及聊天区自己的动作。
use super::*;
use crate::kit::{Entry, Size, icon};
use std::time::{Duration, Instant};

const COPY_SHOWN: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug)]
pub(crate) enum ChatAction {
    Edit(EditAction),
    Copy(String),
    /// 复制消息中的代码，代码块内短暂显示“已复制”。
    CopyCode(i64, String),
    CopyShown,
    TaskReply {
        room: i64,
        id: i64,
        source: String,
        url: String,
    },
    Pick(Pick),
    /// 询问后撤回所选消息。
    AskRetract,
    Retract,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Pick {
    Press(i64),
    Over(i64),
    /// 拖到列表边缘以外时滚动。
    Scroll(f32),
    Release,
}

/// 标题栏和右键菜单共用的操作。
struct Tool {
    icon: kit::Glyph,
    label: &'static str,
    danger: bool,
    action: Option<Action>,
}

impl App {
    pub(crate) fn chat_update(&mut self, action: ChatAction) -> Task<Action> {
        match action {
            ChatAction::Edit(action) => return self.edit_update(action),
            ChatAction::Copy(text) => return iced::clipboard::write(text),
            ChatAction::CopyCode(id, code) => {
                let copies = &mut self.timeline.code_copies;
                copies.retain(|copy| (copy.0, &copy.1) != (id, &code));
                copies.push((id, code.clone(), Instant::now()));
                let shown = Task::perform(tokio::time::sleep(COPY_SHOWN), |()| {
                    Action::Chat(ChatAction::CopyShown)
                });
                return iced::clipboard::write(code).chain(shown);
            }
            ChatAction::TaskReply {
                room,
                id,
                source,
                url,
            } => {
                let message = find(&self.timeline.messages, id);
                if room == self.timeline.id
                    && self.can_post_to(room)
                    && message["markdown"] == true
                    && message["deleted"] != true
                    && message["text"] == source
                    && let Some(command) = chat_ui_media::rich_text::task_command(&url)
                {
                    self.submit(Command::Send(
                        json!({"conversation":room,"text":command,"reply_to":id}),
                        None,
                    ));
                }
            }
            ChatAction::CopyShown => {
                let copies = &mut self.timeline.code_copies;
                copies.retain(|copy| copy.2.elapsed() < COPY_SHOWN);
            }
            ChatAction::Pick(Pick::Press(id)) => {
                self.timeline.press_row(id, self.modifiers.shift());
            }
            ChatAction::Pick(Pick::Over(id)) => self.timeline.drag_to(id),
            ChatAction::Pick(Pick::Scroll(y)) => {
                return operation::scroll_by("messages", operation::AbsoluteOffset { x: 0., y });
            }
            ChatAction::Pick(Pick::Release) => self.timeline.release_row(),
            ChatAction::AskRetract => {
                let count = self.timeline.selection.len();
                self.push_dialog(Dialog::Confirm(Confirm::new(
                    "撤回所选消息",
                    format!("撤回这 {count} 条消息后，所有成员都将看到撤回提示。"),
                    "撤回消息",
                    Action::Chat(ChatAction::Retract),
                )));
            }
            ChatAction::Retract if self.connected && self.owns_selection() => {
                self.retract_selection();
            }
            ChatAction::Retract => {}
        }
        Task::none()
    }

    fn selection_tools(&self) -> Vec<Tool> {
        let ids = self.timeline.selection.iter().copied().collect();
        let mut tools = vec![
            Tool {
                icon: icon!("copy"),
                label: "复制所选消息",
                danger: false,
                action: Some(Action::CopySelection),
            },
            Tool {
                icon: icon!("send"),
                label: "转发所选消息",
                danger: false,
                action: self
                    .can_forward_selection()
                    .then_some(Action::Show(Dialog::Forward(ids))),
            },
        ];
        if self.owns_selection() {
            tools.push(Tool {
                icon: icon!("trash"),
                label: "撤回所选消息",
                danger: true,
                action: self
                    .connected
                    .then_some(Action::Chat(ChatAction::AskRetract)),
            });
        }
        tools
    }

    pub(super) fn selection_entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> = self
            .selection_tools()
            .into_iter()
            .map(|tool| {
                let enabled = tool.action.is_some();
                let action = tool.action.unwrap_or(Action::CopySelection);
                let entry = Entry::new(tool.icon, tool.label, action).enabled(enabled);
                if tool.danger { entry.danger() } else { entry }
            })
            .collect();
        entries.push(Entry::separator());
        entries.push(Entry::plain("取消选择", Action::ToggleSelection(0)));
        entries
    }

    /// 代替标题栏显示。与 Qt 一样没有底部分隔线。
    pub(super) fn selection_bar(&self) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let side = kit.metrics().chat.selection_button;
        let icon_side = kit.metrics().icon.action;
        let button =
            |icon, color, hint, action| self.bar_tool(icon, side, icon_side, color, hint, action);
        let count = format!("已选 {} 条", self.timeline.selection.len());
        let mut bar = row![
            button(
                icon!("back"),
                c.text,
                "取消选择 (Esc)",
                Some(Action::ToggleSelection(0))
            ),
            kit.text(count, Size::Body).width(Fill)
        ]
        .spacing(SPACING)
        .align_y(Center);
        for tool in self.selection_tools() {
            let color = if tool.danger { c.danger } else { c.text };
            let hint = match tool.action {
                Some(Action::CopySelection) => "复制所选消息 (Ctrl+C)",
                _ => tool.label,
            };
            bar = bar.push(button(tool.icon, color, hint, tool.action));
        }
        let left = f32::from(kit.metrics().message.side_margin);
        container(bar)
            .padding(iced::Padding::ZERO.left(left).right(16))
            .width(Fill)
            .center_y(self.header_height())
            .into()
    }
}

const SPACING: f32 = 6.;
