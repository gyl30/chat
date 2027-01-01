//! 好友、群聊和频道的弹窗。每个弹窗取回的数据只放在它自己的状态里。
mod add_friend;
mod channels;
mod friends;
mod governance;
mod groups;
mod history;
mod join;
mod manage;
mod members;
mod picker;
mod profile;
mod publish;
mod requests;
mod room;
mod rows;

use super::*;
use crate::kit::{
    Confirm, Entry, Glyph, Line, Look, Person, Popup, Press, Prompt, Size, Spot, icon, press,
};
use chat_client::natural_compare;
use iced::widget::mouse_area;
pub(crate) use rows::Rows;

const ROW_AVATAR: u16 = 40;

type Answer = Result<Value, String>;

#[derive(Default)]
pub(crate) struct People {
    /// 每次打开弹窗或发起查询时递增，用来丢弃迟到的结果。
    turn: u64,
    /// 列表中的当前行，值为行控件的 id。
    pub(crate) current: Option<String>,
    friends: friends::Friends,
    add_friend: add_friend::AddFriend,
    profile: profile::Profile,
    groups: groups::Groups,
    histories: Vec<history::History>,
    requests: requests::Requests,
    room: room::Room,
    picker: picker::Picker,
    join: join::Join,
    channels: channels::Channels,
    publish: publish::Publish,
}

#[derive(Clone, Debug)]
pub(crate) enum PeopleAction {
    Friends(friends::Event),
    AddFriend(add_friend::Event),
    Profile(profile::Event),
    Groups(groups::Event),
    Requests(requests::Event),
    History(history::Event),
    Room(room::Event),
    Picker(picker::Event),
    Join(join::Event),
    Channels(channels::Event),
    Publish(publish::Event),
    Step(sidebar::Step),
    /// 翻页找到的目标行。
    Enter(String),
    /// 打开与该好友的会话。
    Chat(i64),
    /// 复制文字，不显示提示。
    Copy(String),
    /// 只需要在失败时提示的操作已完成。
    Changed(Result<(), String>),
}

impl From<PeopleAction> for Action {
    fn from(action: PeopleAction) -> Self {
        Self::People(action)
    }
}

impl People {
    fn next_turn(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.friends.dragging = None;
    }
}

/// 群名和频道名：不能为空白，最多 256 字节，不含控制书写方向的字符。
fn valid_title(title: &str) -> bool {
    !title.trim().is_empty()
        && title.len() <= 256
        && !title
            .chars()
            .any(|c| c == '\0' || chat_protocol::directional(c))
}

fn contains(user: &Value, needle: &str) -> bool {
    ["remark", "nickname", "username"]
        .iter()
        .any(|key| string(&user[key]).to_lowercase().contains(needle))
}

fn needle(query: &str) -> String {
    query.trim().to_lowercase()
}

impl App {
    /// 准备弹窗的内容并开始加载。不能打开时返回需要提示的原因。
    pub(crate) fn open_people(&mut self, dialog: &Dialog) -> Result<Task<Action>, &'static str> {
        if matches!(
            dialog,
            Dialog::Friends
                | Dialog::AddFriend
                | Dialog::Groups
                | Dialog::CreateGroup
                | Dialog::Invite(_)
                | Dialog::Room(_)
                | Dialog::Channels
        ) {
            self.people.current = None;
        }
        Ok(match *dialog {
            Dialog::Friends => self.open_friends(),
            Dialog::AddFriend => self.open_add_friend(),
            Dialog::User(user) => self.open_profile(user),
            Dialog::Profile => self.open_profile(self.user),
            Dialog::Groups => self.open_groups(),
            Dialog::JoinRequests => self.open_requests(None),
            Dialog::CreateGroup => self.open_picker(None)?,
            Dialog::Invite(room) => self.open_picker(Some(room))?,
            Dialog::JoinGroup => self.open_join(),
            Dialog::Room(room) if self.access(room).channel() => self.open_channels(room)?,
            Dialog::Room(room) => self.open_room(room),
            Dialog::Channels => self.open_channels(0)?,
            Dialog::Publish(room) => self.open_publish(room),
            _ => Task::none(),
        })
    }

    pub(crate) fn people_view(&self, dialog: &Dialog) -> Option<Ui<'_>> {
        Some(match dialog {
            Dialog::Friends => self.friends_view(),
            Dialog::AddFriend => self.add_friend_view(),
            Dialog::User(user) => self.profile_view(*user),
            Dialog::Profile => self.profile_view(self.user),
            Dialog::Groups => self.groups_view(),
            Dialog::JoinRequests => self.requests_dialog(),
            Dialog::CreateGroup | Dialog::Invite(_) => self.picker_view(),
            Dialog::JoinGroup => self.join_view(),
            Dialog::Room(room) if *room == self.people.channels.focus => self.channels_view(),
            Dialog::Room(_) => self.room_view(),
            Dialog::Announcement(_) => self.announcement_view(),
            Dialog::Description(_) => self.description_view(),
            Dialog::MuteMember(..) => self.mute_view(),
            Dialog::Channels => self.channels_view(),
            Dialog::Publish(_) => self.publish_view(),
            _ => return None,
        })
    }

    pub(crate) fn people_update(&mut self, action: PeopleAction) -> Task<Action> {
        match action {
            PeopleAction::Friends(event) => self.friends_update(event),
            PeopleAction::AddFriend(event) => self.add_friend_update(event),
            PeopleAction::Profile(event) => self.profile_update(event),
            PeopleAction::Groups(event) => self.groups_update(event),
            PeopleAction::Requests(event) => self.requests_update(event),
            PeopleAction::History(event) => self.history_update(event),
            PeopleAction::Room(event) => self.room_update(event),
            PeopleAction::Picker(event) => self.picker_update(event),
            PeopleAction::Join(event) => self.join_update(event),
            PeopleAction::Channels(event) => self.channels_update(event),
            PeopleAction::Publish(event) => self.publish_update(event),
            PeopleAction::Step(step) => self.move_row(step),
            PeopleAction::Enter(row) => self.enter_row(row),
            PeopleAction::Chat(user) => self.chat_with(user),
            PeopleAction::Copy(text) => iced::clipboard::write(text),
            PeopleAction::Changed(result) => {
                match result {
                    Ok(()) => self.reload_contacts(),
                    Err(reason) => self.fail(reason),
                }
                Task::none()
            }
        }
    }

    /// 服务器通知到达后更新打开着的弹窗。
    pub(crate) fn people_event(&mut self, event: &Event) -> Task<Action> {
        match event {
            Event::Notification(method, params) => Task::batch([
                self.profile_changed(method, params),
                self.history_changed(method, params),
                self.room_notified(method, params),
            ]),
            Event::Conversations(_) | Event::Conversation(_) => {
                self.room_changed();
                self.requests_changed()
            }
            Event::Online(_) => self.history_connection(true),
            Event::Offline => {
                self.requests_offline();
                self.room_offline();
                self.join_offline();
                self.channels_offline();
                self.history_connection(false)
            }
            _ => Task::none(),
        }
    }

    fn ask(
        &mut self,
        method: &'static str,
        params: Value,
        then: impl FnOnce(Answer) -> PeopleAction + Send + 'static,
    ) -> Task<Action> {
        self.request(method, params, move |result| then(result).into())
    }

    /// 修改联系人资料，失败时提示原因。
    fn change_contacts(&mut self, method: &'static str, params: Value) -> Task<Action> {
        self.ask(method, params, |result| {
            PeopleAction::Changed(result.map(drop))
        })
    }

    fn is_friend(&self, user: i64) -> bool {
        !find(items(&self.data.contacts["users"]), user).is_null()
    }

    /// 与该用户的单聊，没有时为 Null。
    fn direct_room(&self, user: i64) -> &Value {
        self.data
            .conversations
            .iter()
            .find(|room| room["kind"] == "direct" && room["user"] == user)
            .unwrap_or(&Value::Null)
    }

    fn chat_with(&mut self, user: i64) -> Task<Action> {
        let room = self.direct_room(user);
        if room["id"].is_i64() && room["hidden"] != true {
            return self.open(number(&room["id"]), None);
        }
        self.close_dialogs();
        self.call("open_direct_conversation", json!({"user":user}));
        Task::none()
    }

    /// 列表弹窗内容的宽度，不含边框。
    fn list_width(&self) -> f32 {
        f32::from(self.skin().metrics.dialog.narrow_width) - 2.
    }

    fn list_search<'a>(&self, search: Ui<'a>) -> Ui<'a> {
        container(search)
            .padding(margins(self.skin().metrics.sidebar.list_search_margins))
            .into()
    }

    /// 用户列表中的一行，名称下面只在在线时显示状态。
    fn user_row<'a>(&'a self, user: &'a Value, width: f32) -> Person<'a> {
        let kit = self.kit();
        let id = number(&user["id"]);
        let online = self.data.presence.is_online(id);
        Person {
            avatar: self.list_avatar(name(user), id, ROW_AVATAR),
            avatar_size: ROW_AVATAR,
            on_avatar: Some(Action::Show(Dialog::User(id))),
            name: name(user).to_owned(),
            about: if online {
                "在线".into()
            } else {
                String::new()
            },
            about_color: kit.colors().online,
            online,
            trailing: None,
            height: kit.metrics().list.user_row_height,
            width,
        }
    }
}
