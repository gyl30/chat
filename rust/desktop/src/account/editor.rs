use super::*;
use iced::widget::column;

const NICKNAME: &str = "nickname";
const NICKNAME_LABEL: &str = "昵称（最多 32 个字符）";
const SIGNATURE_LABEL: &str = "个性签名（最多 128 个字符）";

#[derive(Default)]
pub(super) struct Form {
    nickname: String,
    signature: String,
}

impl Form {
    fn valid(&self) -> bool {
        !self
            .nickname
            .chars()
            .any(|c| c == '\0' || chat_protocol::directional(c))
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Nickname(String),
    Signature(String),
    Save,
    Saved(Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Editor(event).into()
    }
}

impl App {
    pub(super) fn open_editor(&mut self) -> Task<Action> {
        let profile = self.own_profile();
        self.account.editor = Form {
            nickname: string(&profile["nickname"]).into(),
            signature: string(&profile["signature"]).into(),
        };
        operation::focus(NICKNAME)
    }

    pub(super) fn editor_update(&mut self, event: Event) -> Task<Action> {
        let form = &mut self.account.editor;
        match event {
            Event::Nickname(value) => form.nickname = value,
            Event::Signature(value) => form.signature = value,
            Event::Save if form.valid() => {
                let params = json!({"nickname":form.nickname,"signature":form.signature});
                self.remove_dialog(&Dialog::EditProfile);
                return self.request("set_user_profile", params, |result| {
                    Event::Saved(result.map(drop)).into()
                });
            }
            Event::Save => {}
            Event::Saved(Ok(())) => {
                self.call("get_user_profile", json!({"user":self.user}));
                return self.reload_own_profile();
            }
            Event::Saved(Err(reason)) => self.fail(reason),
        }
        Task::none()
    }

    pub(super) fn editor_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let form = &self.account.editor;
        let field = |value: &str, change: fn(String) -> Event| {
            kit.input("", value)
                .on_input(move |value| change(value).into())
                .on_submit(Event::Save.into())
        };
        let width = [NICKNAME_LABEL, SIGNATURE_LABEL]
            .map(|label| kit.width(label, Size::Body, kit.regular_font()).ceil())
            .into_iter()
            .fold(0., f32::max);
        form_dialog(
            kit,
            "编辑个人资料",
            width,
            column![
                kit.text(NICKNAME_LABEL, Size::Body),
                field(&form.nickname, Event::Nickname).id(NICKNAME),
                kit.text(SIGNATURE_LABEL, Size::Body),
                field(&form.signature, Event::Signature),
            ],
            [
                form_button(
                    kit,
                    "Save",
                    Look::Plain,
                    form.valid().then(|| Event::Save.into()),
                ),
                form_button(kit, "Cancel", Look::Plain, Some(Action::Close)),
            ],
        )
    }
}
