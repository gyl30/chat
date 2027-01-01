use super::*;
use iced::{Padding, widget::column};

const LIST: &str = "groups";
const SEARCH: &str = "groups-search";

#[derive(Default)]
pub(crate) struct Groups {
    above: std::cell::Cell<f32>,
    query: String,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Query(String),
    OpenFirst,
    Menu(i64, Spot),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Groups(event).into()
    }
}

fn row_id(room: i64) -> String {
    format!("group:{room}")
}

fn detail(room: &Value, now: i64) -> String {
    let mut parts = vec![format!("{} 位成员", number(&room["member_count"]))];
    match number(&room["speech_role"]) {
        2 => parts.push("群主".into()),
        1 => parts.push("管理员".into()),
        _ => {}
    }
    let until = number(&room["speech_until"]);
    if room["group_muted"] == true {
        parts.push("全员禁言".into());
    } else if number(&room["speech_role"]) == 0 && (until == -1 || until > now) {
        parts.push("你已被禁言".into());
    }
    let requests = number(&room["join_requests"]);
    if requests > 0 {
        parts.push(format!("{requests} 个入群申请"));
    }
    parts.join(" · ")
}

impl App {
    /// 按名称排序的群聊，`query` 为空时返回全部。
    pub(super) fn groups(&self, query: &str) -> Vec<&Value> {
        let needle = needle(query);
        let mut rooms: Vec<_> = self
            .data
            .conversations
            .iter()
            .filter(|room| room["kind"] == "group")
            .filter(|room| needle.is_empty() || contains(room, &needle))
            .collect();
        rooms.sort_by(|a, b| natural_compare(name(a), name(b)));
        rooms
    }

    pub(super) fn group_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self
                .groups(&self.people.groups.query)
                .iter()
                .map(|room| row_id(number(&room["id"])))
                .collect(),
        }
    }

    pub(super) fn open_groups(&mut self) -> Task<Action> {
        self.people.groups = Groups::default();
        operation::focus(SEARCH)
    }

    pub(super) fn groups_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Query(query) => {
                self.people.groups.query = query;
                self.people.current = None;
                return super::rows::reset_scroll(LIST, &self.people.groups.above);
            }
            Event::OpenFirst => {
                let first = self.groups(&self.people.groups.query);
                if let Some(room) = first.first().map(|room| number(&room["id"])) {
                    return self.open(room, None);
                }
            }
            Event::Menu(room, spot) => {
                self.people.current = Some(row_id(room));
                let entries = vec![
                    Entry::plain("发消息", Action::Open(room, None)),
                    Entry::plain("群资料", Action::Show(Dialog::Room(room))),
                ];
                return self.handle(Popup::at_cursor(spot, entries));
            }
        }
        Task::none()
    }

    pub(super) fn groups_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let query = &self.people.groups.query;
        let search = kit.search("搜索群聊", query, |field| {
            field
                .id(SEARCH)
                .on_input(|query| Event::Query(query).into())
                .on_submit(Event::OpenFirst.into())
        });
        let rooms = self.groups(query);
        let content: Ui<'_> = if rooms.is_empty() {
            let (icon, message) = if query.trim().is_empty() {
                (icon!("groups"), "暂无群聊")
            } else {
                (icon!("search"), "未找到群聊")
            };
            kit.empty_state(Some(icon), message, "", Vec::new())
        } else {
            let list = column(
                rooms
                    .into_iter()
                    .enumerate()
                    .map(|(index, room)| self.group_row(room, index == 0)),
            );
            kit.scroll(list)
                .id(LIST)
                .remember_y(&self.people.groups.above)
                .height(Fill)
                .into()
        };
        let button = |label, dialog| {
            kit.button(label, Look::Footer)
                .on_press_maybe(self.connected.then_some(Action::Show(dialog)))
                .into()
        };
        kit.list_dialog(
            "群聊",
            self.list_height(),
            column![self.list_search(search), content],
            vec![
                button("创建群聊", Dialog::CreateGroup),
                button("加入群聊", Dialog::JoinGroup),
            ],
        )
    }

    fn group_row<'a>(&'a self, room: &'a Value, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().list;
        let id = number(&room["id"]);
        let width = self.list_width() - 44. - f32::from(sizes.group_avatar);
        let title = kit.elide(name(room), Size::Title, kit.semibold_font(), width);
        let detail = kit.elide(&detail(room, now()), Size::Meta, kit.regular_font(), width);
        // QRect 的下边界包含在行内。群名和说明分别锚在中心上方 1px、下方 2px。
        let middle = f32::from(sizes.group_row_height.saturating_sub(1) / 2);
        let picture = self.avatar_sized(name(room), id, true, sizes.group_avatar);
        let labels = column![
            kit.semibold(title, Size::Title)
                .color(crate::appearance::rgb(kit.colors().text)),
            kit.secondary(detail, Size::Meta)
        ]
        .spacing(3)
        .padding(Padding::ZERO.top((middle - kit.line(Size::Title) - 1.).max(0.)));
        let offset = (middle - f32::from(sizes.group_avatar / 2)).max(0.);
        let content = row![
            container(picture).padding(Padding::ZERO.top(offset)),
            labels
        ]
        .spacing(12);
        let row = press(content)
            .width(Fill)
            .height(f32::from(sizes.group_row_height))
            .padding([0, 16])
            .on_press(Action::Open(id, None))
            .on_context(move |spot| Event::Menu(id, spot).into());
        self.list_row(row, row_id(id), first).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn group_list_restores_on_return_and_resets_for_a_search_or_reopening() {
        use iced::{
            Font, Pixels, Renderer,
            advanced::{clipboard, mouse, renderer::Headless, widget::operation::scrollable},
        };
        use iced_runtime::{UserInterface, user_interface::Cache};

        let mut app = App::default();
        app.data.conversations = (1..=30)
            .map(|id| json!({"id":id,"kind":"group","username":format!("项目组{id}")}))
            .collect();
        let mut renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.), None)
            .await
            .unwrap();
        // 模拟嵌套弹窗改变层级，每次都从全新的控件树读取第一帧的位置。
        let mut position = |app: &App, delta: f32| {
            let mut ui = UserInterface::build(
                app.groups_view(),
                iced::Size::new(960., 720.),
                Cache::new(),
                &mut renderer,
            );
            if delta != 0. {
                ui.operate(
                    &renderer,
                    &mut scrollable::scroll_by(
                        LIST.into(),
                        scrollable::AbsoluteOffset { x: 0., y: delta },
                    ),
                );
            }
            let redraw = iced::window::Event::RedrawRequested(std::time::Instant::now());
            let _ = ui.update(
                &[iced::Event::Window(redraw)],
                mouse::Cursor::Unavailable,
                &mut renderer,
                &mut clipboard::Null,
                &mut Vec::new(),
            );
            app.people.groups.above.get()
        };
        let _ = app.show(Dialog::Groups);
        assert_eq!(position(&app, 410.), 410.);
        let _ = app.show(Dialog::Room(8));
        app.pop_dialog();
        assert_eq!(position(&app, 0.), 410.);
        let _ = app.groups_update(Event::Query("项目".into()));
        assert_eq!(position(&app, 0.), 0.);
        assert_eq!(position(&app, 320.), 320.);
        app.pop_dialog();
        let _ = app.show(Dialog::Groups);
        assert_eq!(position(&app, 0.), 0.);
    }

    #[test]
    fn the_detail_names_the_role_mute_and_waiting_requests() {
        let owner = json!({"member_count":8,"speech_role":2,"join_requests":3});
        assert_eq!(detail(&owner, 0), "8 位成员 · 群主 · 3 个入群申请");
        let muted = json!({"member_count":2,"speech_role":0,"speech_until":50});
        assert_eq!(detail(&muted, 10), "2 位成员 · 你已被禁言");
        assert_eq!(detail(&muted, 60), "2 位成员");
        let all = json!({"member_count":2,"speech_role":1,"group_muted":true});
        assert_eq!(detail(&all, 0), "2 位成员 · 管理员 · 全员禁言");
    }
}
