//! 合并转发的聊天记录。
use super::{GAP, MARGIN, RecordAction};
use crate::{
    appearance::rgb,
    chat::{SnapshotEvent, clock_label, file_row, snapshot, transfer_label},
    files::{FileAction, state::Phase},
    kit::{Entry, Look, Place, Popup, Size, Spot, press},
    view::{Ui, date, margins},
    *,
};
use chat_client::DownloadSource;
use chat_ui_media::size_text;
use iced::{
    Center, Fill, Padding,
    widget::{column, container, image, row, space},
};
use std::time::Duration;

const LIST: &str = "bundle";
const HEIGHT: f32 = 540.;
const COPIED: Duration = Duration::from_millis(1500);
const PICTURE: (f32, f32) = (200., 100.);

#[derive(Default)]
pub(crate) struct Bundle {
    room: i64,
    message: i64,
    rows: Vec<Value>,
    next: i64,
    /// 每次打开时递增，用来丢弃上一份记录的答复。
    turn: u64,
    loading: bool,
    error: String,
    copied: Vec<Copied>,
}

/// 刚刚复制过的代码块。
struct Copied {
    position: i64,
    block: usize,
    until: Instant,
}

#[derive(Clone, Debug)]
pub(crate) enum BundleAction {
    Loaded(u64, Result<Value, String>),
    More,
    Scrolled(Place),
    Body(i64, SnapshotEvent),
    CopyCode(i64, usize, String),
    /// 复制提示到期。
    Faded,
    Menu(i64, Spot),
}

impl From<BundleAction> for Action {
    fn from(action: BundleAction) -> Self {
        Self::Record(RecordAction::Bundle(action))
    }
}

impl Bundle {
    pub fn item(&self, message: i64, position: i64) -> Option<&Value> {
        let mut rows = self.rows.iter();
        rows.find(|row| self.message == message && row["position"] == position)
    }

    fn receive(&mut self, turn: u64, result: Result<Value, String>) {
        if turn != self.turn {
            return;
        }
        self.loading = false;
        match result {
            Ok(page) => {
                self.rows.extend_from_slice(items(&page["items"]));
                self.next = number(&page["next"]);
            }
            Err(reason) => {
                self.error = reason;
                self.next = 0;
            }
        }
    }

    /// 原消息已撤回或随历史一起清空。
    fn discarded(&self, method: &str, params: &Value) -> bool {
        if params["conversation"] != self.room {
            return false;
        }
        match method {
            "message_updated" => params["id"] == self.message && params["deleted"] == true,
            "conversation_view" => {
                params["action"] == "clear" && number(&params["through"]) >= self.message
            }
            "conversation" => params["removed"] == true,
            _ => false,
        }
    }

    fn copied(&mut self, position: i64, block: usize, now: Instant) {
        self.copied
            .retain(|copied| (copied.position, copied.block) != (position, block));
        self.copied.push(Copied {
            position,
            block,
            until: now + COPIED,
        });
    }
}

fn copy(label: &str, text: String) -> Entry {
    Entry::plain(label, Action::Chat(chat::ChatAction::Copy(text)))
}

impl App {
    pub(super) fn open_bundle(&mut self, message: i64) -> Task<Action> {
        self.records.bundle = Bundle {
            room: self.timeline.id,
            message,
            turn: self.records.bundle.turn + 1,
            ..Bundle::default()
        };
        self.push_dialog(Dialog::Bundle);
        self.fetch_bundle()
    }

    fn fetch_bundle(&mut self) -> Task<Action> {
        let state = &mut self.records.bundle;
        state.loading = true;
        let turn = state.turn;
        let mut params = json!({"conversation":state.room,"message":state.message});
        if state.next > 0 {
            params["after"] = state.next.into();
        }
        self.request("get_forwarded_messages", params, move |result| {
            BundleAction::Loaded(turn, result).into()
        })
    }

    pub(super) fn bundle_changed(&mut self, method: &str, params: &Value) {
        if self.dialogs.contains(&Dialog::Bundle) && self.records.bundle.discarded(method, params) {
            self.close_dialogs();
        }
    }

    pub(super) fn bundle_update(&mut self, action: BundleAction) -> Task<Action> {
        let state = &mut self.records.bundle;
        match action {
            BundleAction::Loaded(turn, result) => state.receive(turn, result),
            BundleAction::Scrolled(place) if place.above <= 0. || place.below > 0. => {}
            BundleAction::More | BundleAction::Scrolled(_) => {
                if state.next > 0 && !state.loading {
                    return self.fetch_bundle();
                }
            }
            BundleAction::Body(_, SnapshotEvent::Link(url)) => {
                return Task::done(Action::Link(url));
            }
            BundleAction::Body(position, SnapshotEvent::CopyCode(block, code))
            | BundleAction::CopyCode(position, block, code) => {
                state.copied(position, block, Instant::now());
                let fade = Task::perform(tokio::time::sleep(COPIED), |()| BundleAction::Faded);
                return Task::batch([iced::clipboard::write(code), fade.map(Action::from)]);
            }
            BundleAction::Faded => {
                let now = Instant::now();
                state.copied.retain(|copied| copied.until > now);
            }
            BundleAction::Body(position, SnapshotEvent::Context(spot, subject)) => {
                let Some(item) = state.item(state.message, position) else {
                    return Task::none();
                };
                let mut entries = Vec::new();
                if !subject.selection.is_empty() {
                    entries.push(copy("复制选中文字", subject.selection));
                }
                entries.push(copy("复制原文", string(&item["body"]).into()));
                if subject.code.is_some() || subject.link.is_some() {
                    entries.push(Entry::separator());
                }
                if let Some((block, code)) = subject.code {
                    let action = BundleAction::CopyCode(position, block, code);
                    entries.push(Entry::plain("复制代码", action.into()));
                }
                if let Some(link) = subject.link {
                    entries.push(Entry::plain("打开链接", Action::Link(link.clone())));
                    entries.push(copy("复制链接", link));
                }
                return Task::done(Popup::at_cursor(spot, entries));
            }
            BundleAction::Menu(position, spot) => {
                let source = DownloadSource {
                    conversation: state.room,
                    message: state.message,
                    item: Some(position),
                };
                let save = FileAction::Download(source.message, source.item);
                let mut entries = vec![Entry::plain("另存为", Action::Files(save))];
                entries.extend(self.download_menu(source));
                return Task::done(Popup::at_cursor(spot, entries));
            }
        }
        Task::none()
    }

    pub(super) fn bundle_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.records.bundle;
        let sizes = kit.metrics();
        let body = if state.error.is_empty() {
            let entries = column(state.rows.iter().map(|item| self.bundle_entry(item)))
                .spacing(GAP)
                .padding(margins(sizes.profile.bundle_stream_margins));
            let list = kit
                .scroll(entries)
                .id(LIST)
                .on_scroll(|place| BundleAction::Scrolled(place).into())
                .width(Fill)
                .height(Fill);
            column![list].push((state.next > 0).then(|| {
                kit.button("加载更多", Look::Plain)
                    .width(Fill)
                    .on_press_maybe((!state.loading).then_some(BundleAction::More.into()))
            }))
        } else {
            column![container(kit.text(state.error.as_str(), Size::Body)).center_y(Fill)]
        };
        kit.dialog_box(
            column![
                kit.dialog_title("聊天记录", None),
                body.spacing(GAP).padding(MARGIN).height(Fill)
            ],
            f32::from(sizes.dialog.wide_width),
            HEIGHT,
        )
    }

    fn bundle_entry<'a>(&'a self, item: &'a Value) -> Ui<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let position = number(&item["position"]);
        let heading = row![
            kit.semibold(string(&item["author"]), Size::Body)
                .color(rgb(kit.colors().message_sender))
                .width(Fill),
            kit.secondary(date(&item["created"], "%Y-%m-%d %H:%M"), Size::Small)
        ]
        .spacing(GAP)
        .align_y(Center);
        let content = column![heading]
            .spacing(f32::from(sizes.bundle_spacing))
            .padding(margins(sizes.bundle_margins));
        if !string(&item["filename"]).is_empty() {
            let caption = string(&item["caption"]);
            return content
                .push(self.bundle_file(item, position))
                .push((!caption.is_empty()).then(|| {
                    snapshot(kit, caption, false, Vec::new(), move |event| {
                        BundleAction::Body(position, event).into()
                    })
                }))
                .into();
        }
        let copied = self.records.bundle.copied.iter();
        let copied = copied.filter(|copied| copied.position == position);
        content
            .push(snapshot(
                kit,
                string(&item["body"]),
                item["markdown"] == true,
                copied.map(|copied| copied.block).collect(),
                move |event| BundleAction::Body(position, event).into(),
            ))
            .into()
    }

    fn bundle_file<'a>(&'a self, item: &'a Value, position: i64) -> Ui<'a> {
        let kit = self.kit();
        let message = self.records.bundle.message;
        let picture = string(&item["media_type"]).starts_with("image/");
        let phase = self.download_phase(message, Some(position));
        let size = number(&item["size"]).max(0) as u64;
        let mut about = vec![size_text(size, 1), transfer_label(&phase, size)];
        about.retain(|part| !part.is_empty());
        let voice = &item["voice"];
        let name = if voice.is_object() {
            format!("[语音] {}", clock_label(number(&voice["duration_ms"])))
        } else {
            string(&item["filename"]).to_owned()
        };
        let press_action = match phase {
            Phase::Checking | Phase::Running { .. } | Phase::Failed(_) => {
                FileAction::Activate(message, Some(position))
            }
            _ if picture => FileAction::Preview(message, Some(position)),
            Phase::Done => FileAction::Activate(message, Some(position)),
            _ => FileAction::Download(message, Some(position)),
        };
        let shown = (picture && phase == Phase::Done)
            .then(|| self.downloaded(message, Some(position)))
            .flatten()
            .map(|path| {
                container(image(image::Handle::from_path(path)))
                    .max_width(PICTURE.0)
                    .max_height(PICTURE.1)
            });
        let row = file_row(kit, name, about.join(" · "), phase, picture);
        let button = press(column![].push(shown).push(row))
            .width(Fill)
            .padding(Padding::from([4, 6]))
            .on_press(Action::Files(press_action))
            .on_context(move |spot| BundleAction::Menu(position, spot).into())
            .paint(move |status, focused| kit.list_row(false)(status, focused));
        let tip = string(&item["filename"]);
        if voice.is_object() || tip.is_empty() {
            return column![button, space::vertical().height(0)].into();
        }
        kit.tooltip(button, tip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened() -> Bundle {
        Bundle {
            room: 7,
            message: 40,
            turn: 2,
            loading: true,
            ..Bundle::default()
        }
    }

    #[test]
    fn pages_follow_the_cursor_and_an_error_replaces_them() {
        let mut state = opened();
        state.receive(1, Ok(json!({"items":[{"position":0}],"next":9})));
        assert!(state.rows.is_empty() && state.loading);
        state.receive(2, Ok(json!({"items":[{"position":0}],"next":1})));
        state.receive(2, Ok(json!({"items":[{"position":1}]})));
        assert_eq!((state.rows.len(), state.next), (2, 0));
        assert!(state.item(40, 1).is_some() && state.item(41, 1).is_none());
        state.receive(2, Err("已断开".into()));
        assert_eq!(state.error, "已断开");
    }

    #[test]
    fn the_dialog_closes_with_its_message() {
        let state = opened();
        let clear = |through| json!({"conversation":7,"action":"clear","through":through});
        assert!(state.discarded("conversation_view", &clear(40)));
        assert!(!state.discarded("conversation_view", &clear(39)));
        let updated = |id, room| json!({"conversation":room,"id":id,"deleted":true});
        assert!(state.discarded("message_updated", &updated(40, 7)));
        assert!(!state.discarded("message_updated", &updated(41, 7)));
        assert!(!state.discarded("message_updated", &updated(40, 8)));
    }

    #[test]
    fn copying_again_extends_the_hint() {
        let mut state = opened();
        let start = Instant::now();
        state.copied(0, 1, start);
        state.copied(0, 1, start + COPIED);
        assert_eq!(state.copied.len(), 1);
        assert_eq!(state.copied[0].until, start + 2 * COPIED);
    }
}
