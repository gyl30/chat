//! 会话中的图片、文件和链接。
use super::RecordAction;
use crate::{
    appearance::rgb,
    chat::{file_row, transfer_label},
    files::{FileAction, state::Phase},
    kit::{Entry, Glyph, Look, Place, Popup, Size, Spot, icon, press},
    panels::people::Rows,
    sidebar::excerpt,
    view::Ui,
    *,
};
use ::image::{RgbaImage, imageops};
use chat_client::DownloadSource;
use chat_ui_media::{rich_text, size_text, thumbnails};
use chrono::{DateTime, Local, NaiveDate};
use iced::{
    Fill, Padding, border,
    widget::{column, container, image, image::Handle, row, stack},
};

const LIST: &str = "shared";
const HEIGHT: f32 = 640.;
const LINK_ROW: f32 = 72.;
const DAY: f32 = 38.;
/// 图片区右侧为滚动条留出的宽度。
const GUTTER: f32 = 14.;
/// 缩略图的边长，适合高分屏。
const TILE: u32 = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Category {
    #[default]
    Images,
    Files,
    Links,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::Images, Self::Files, Self::Links];

    pub fn key(self) -> &'static str {
        match self {
            Self::Images => "images",
            Self::Files => "files",
            Self::Links => "links",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Images => "图片",
            Self::Files => "文件",
            Self::Links => "链接",
        }
    }

    pub fn glyph(self) -> Glyph {
        match self {
            Self::Images => icon!("image"),
            Self::Files => icon!("file"),
            Self::Links => icon!("link"),
        }
    }

    fn empty(self) -> &'static str {
        match self {
            Self::Images => "暂无图片",
            Self::Files => "暂无文件",
            Self::Links => "暂无链接",
        }
    }

    fn matches(self, message: &Value) -> bool {
        if message["deleted"] == true {
            return false;
        }
        let file = &message["attachment"];
        let picture = string(&file["media_type"]).starts_with("image/");
        match self {
            Self::Images => picture,
            Self::Files => file.is_object() && !picture && file["voice"].is_null(),
            Self::Links => {
                let text = string(&message["text"]);
                text.contains("http://") || text.contains("https://")
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Shared {
    room: i64,
    category: Category,
    /// 从新到旧。
    rows: Vec<Value>,
    before: i64,
    more: bool,
    loading: bool,
    error: String,
    /// 每次重新读取时递增，用来丢弃迟到的结果。
    turn: u64,
    /// 读取期间收到的修改，按消息编号。
    updates: HashMap<i64, Value>,
    /// 读取第一页期间收到的新消息。
    arrivals: Vec<Value>,
    above: f32,
    tiles: HashMap<i64, Handle>,
}

#[derive(Clone, Debug)]
pub(crate) enum SharedAction {
    Tab(Category),
    Loaded(u64, Result<Value, String>),
    More,
    Scrolled(u64, Place),
    Select(i64),
    Activate(i64),
    Menu(i64, Spot),
}

impl From<SharedAction> for Action {
    fn from(action: SharedAction) -> Self {
        Self::Record(RecordAction::Shared(action))
    }
}

fn id(message: &Value) -> i64 {
    number(&message["id"])
}

fn supersedes(change: &Value, old: &Value) -> bool {
    old["deleted"] != true
        && (change["deleted"] == true || number(&change["edited_at"]) > number(&old["edited_at"]))
}

fn day(message: &Value) -> NaiveDate {
    DateTime::from_timestamp_millis(number(&message["timestamp"]))
        .unwrap_or_default()
        .with_timezone(&Local)
        .date_naive()
}

fn first_link(message: &Value) -> Option<String> {
    let runs = rich_text::linked(string(&message["text"]));
    runs.into_iter().find_map(|run| run.link)
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let place = place.rsplit('@').next().unwrap_or_default();
    match place.split(':').next() {
        Some("") | None => "链接",
        Some(host) => host,
    }
}

fn row_id(message: i64) -> String {
    format!("shared:{message}")
}

/// 每行放几张图片，以及图片的边长。
fn grid(width: f32) -> (usize, f32) {
    let columns = (((width + 24.) / 126.) as usize).max(1);
    (columns, (width / columns as f32).floor())
}

impl Shared {
    pub fn message(&self, message: i64) -> Option<(i64, &Value)> {
        let row = self.rows.iter().find(|row| id(row) == message)?;
        Some((self.room, row))
    }

    fn restart(&mut self) {
        *self = Self {
            room: self.room,
            category: self.category,
            more: true,
            turn: self.turn + 1,
            ..Self::default()
        };
    }

    fn receive(&mut self, turn: u64, result: Result<Value, String>) {
        if turn != self.turn || !self.loading {
            return;
        }
        self.loading = false;
        let updates = std::mem::take(&mut self.updates);
        let page = match result {
            Ok(page) => page,
            Err(reason) => {
                self.error = reason;
                return;
            }
        };
        let mut messages = items(&page["messages"]).to_vec();
        messages.sort_by_key(|message| std::cmp::Reverse(id(message)));
        self.more = page["has_more"] == true && !messages.is_empty();
        let boundary = self.before;
        if let Some(last) = messages.last() {
            self.before = id(last);
        }
        for mut message in messages {
            if boundary > 0 && id(&message) >= boundary {
                continue;
            }
            if let Some(edited) = updates.get(&id(&message))
                && supersedes(edited, &message)
            {
                message = edited.clone();
            }
            if self.category.matches(&message) && self.message(id(&message)).is_none() {
                self.rows.push(message);
            }
        }
        let mut arrivals = std::mem::take(&mut self.arrivals);
        arrivals.sort_by_key(id);
        for message in arrivals {
            self.add(message);
        }
    }

    /// 收到新消息，或者一条消息改成了符合当前类型。
    fn add(&mut self, message: Value) {
        if !self.category.matches(&message) || self.message(id(&message)).is_some() {
            return;
        }
        if self.loading && self.before == 0 {
            self.arrivals.push(message);
            return;
        }
        let newest = match self.rows.first() {
            Some(first) => id(&message) > id(first),
            None => !self.more,
        };
        if newest {
            self.rows.insert(0, message);
        }
    }

    fn update(&mut self, message: &Value) {
        let Some(index) = self.rows.iter().position(|row| id(row) == id(message)) else {
            if self.loading && (self.before == 0 || id(message) < self.before) {
                let known = self.updates.get(&id(message));
                if known.is_none_or(|old| supersedes(message, old)) {
                    self.updates.insert(id(message), message.clone());
                }
            } else {
                self.add(message.clone());
            }
            return;
        };
        if !supersedes(message, &self.rows[index]) {
            return;
        }
        if self.category.matches(message) {
            self.rows[index] = message.clone();
        } else {
            self.rows.remove(index);
        }
    }

    /// 同一天的图片连在一起。
    fn days(&self) -> impl Iterator<Item = &[Value]> {
        self.rows.chunk_by(|a, b| day(a) == day(b))
    }

    /// 滚动到 `above` 时看得见的图片。
    fn visible(&self, width: f32, height: f32) -> Vec<i64> {
        let (columns, side) = grid(width);
        let mut top = 0.;
        let mut shown = Vec::new();
        for day in self.days() {
            top += DAY;
            for line in day.chunks(columns) {
                if top + side > self.above && top < self.above + height {
                    shown.extend(line.iter().map(id));
                }
                top += side;
            }
        }
        shown
    }
}

/// 缩略图周围是透明的空白，取出图片中央的正方形。
fn square(handle: &Handle) -> Option<Handle> {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = handle
    else {
        return None;
    };
    let (width, height) = (*width, *height);
    let picture = RgbaImage::from_raw(width, height, pixels.to_vec())?;
    let clear = |x: u32, y: u32| picture.get_pixel(x, y)[3] == 0;
    let left = (0..width / 2).take_while(|&x| clear(x, height / 2)).count() as u32;
    let top = (0..height / 2).take_while(|&y| clear(width / 2, y)).count() as u32;
    let side = (width - 2 * left).min(height - 2 * top);
    let (x, y) = ((width - side) / 2, (height - side) / 2);
    let centre = imageops::crop_imm(&picture, x, y, side, side);
    let shown = side.min(TILE);
    let tile = imageops::thumbnail(&*centre, shown, shown);
    Some(Handle::from_rgba(shown, shown, tile.into_raw()))
}

impl App {
    pub(super) fn open_shared(&mut self, room: i64, category: Category) -> Task<Action> {
        self.records.shared = Shared {
            room,
            category,
            turn: self.records.shared.turn,
            ..Shared::default()
        };
        self.push_dialog(Dialog::Shared(room, category));
        self.reload_shared()
    }

    fn reload_shared(&mut self) -> Task<Action> {
        self.people.current = None;
        self.records.shared.restart();
        Task::batch([
            operation::scroll_to(LIST, operation::AbsoluteOffset { x: 0., y: 0. }),
            self.fetch_shared(),
        ])
    }

    fn fetch_shared(&mut self) -> Task<Action> {
        let state = &mut self.records.shared;
        if state.loading || !state.more {
            return Task::none();
        }
        state.loading = true;
        state.updates.clear();
        state.error.clear();
        let turn = state.turn;
        let mut params = json!({"conversation":state.room,"category":state.category.key()});
        if state.before > 0 {
            params["before"] = state.before.into();
        }
        self.request("get_messages", params, move |result| {
            SharedAction::Loaded(turn, result).into()
        })
    }

    pub(super) fn shared_changed(&mut self, method: &str, params: &Value) -> Task<Action> {
        let state = &mut self.records.shared;
        let open = |dialog: &Dialog| matches!(dialog, Dialog::Shared(..));
        if params["conversation"] != state.room || !self.dialogs.iter().any(open) {
            return Task::none();
        }
        match method {
            "message" => state.add(params.clone()),
            "message_updated" => state.update(params),
            "conversation_view" if params["action"] == "clear" => self.close_shared(),
            "conversation" if params["removed"] == true => self.close_shared(),
            _ => {}
        }
        self.load_pictures()
    }

    /// 连同盖在上面的弹窗一起关闭。
    pub(super) fn close_shared(&mut self) {
        let open = |dialog: &Dialog| matches!(dialog, Dialog::Shared(..));
        if let Some(index) = self.dialogs.iter().position(open) {
            while self.dialogs.len() > index {
                self.pop_dialog();
            }
        }
    }

    /// 图片页中看得见的图片，和它们所在的会话。
    pub(crate) fn shared_pictures(&mut self) -> Option<(i64, Vec<i64>)> {
        let state = &self.records.shared;
        let open = |dialog: &Dialog| matches!(dialog, Dialog::Shared(..));
        if state.category != Category::Images || !self.dialogs.iter().any(open) {
            return None;
        }
        let mut shown = state.visible(self.shared_width() - GUTTER, HEIGHT);
        shown.retain(|&message| {
            state.message(message).is_some_and(|(_, row)| {
                !state.tiles.contains_key(&message)
                    && thumbnails::picture(row) == Some(thumbnails::Status::Loading)
            })
        });
        let room = state.room;
        shown.retain(|&message| {
            let tile = self.thumbnail(message).as_ref().and_then(square);
            let missing = tile.is_none();
            if let Some(tile) = tile {
                self.records.shared.tiles.insert(message, tile);
            }
            missing
        });
        Some((room, shown))
    }

    fn shared_width(&self) -> f32 {
        let sizes = &self.kit().metrics().dialog;
        f32::from(sizes.wide_width) - 2. - 2. * f32::from(sizes.padding)
    }

    pub(super) fn shared_update(&mut self, action: SharedAction) -> Task<Action> {
        let state = &mut self.records.shared;
        match action {
            SharedAction::Tab(category) => {
                if category != state.category {
                    state.category = category;
                    return self.reload_shared();
                }
            }
            SharedAction::Loaded(turn, result) => {
                state.receive(turn, result);
                return self.load_pictures();
            }
            SharedAction::More => return self.fetch_shared(),
            SharedAction::Scrolled(turn, _) if turn != state.turn => {}
            SharedAction::Scrolled(_, place) => {
                state.above = place.above;
                let more = if place.above > 0. && place.below <= 0. {
                    self.fetch_shared()
                } else {
                    Task::none()
                };
                return Task::batch([more, self.load_pictures()]);
            }
            SharedAction::Select(message) => self.people.current = Some(row_id(message)),
            SharedAction::Activate(message) => {
                self.people.current = Some(row_id(message));
                return self
                    .activate_shared(message)
                    .map_or_else(Task::none, Task::done);
            }
            SharedAction::Menu(message, spot) => {
                self.people.current = Some(row_id(message));
                let entries = self.shared_menu(message);
                return Task::done(Popup::at_cursor(spot, entries));
            }
        }
        Task::none()
    }

    fn activate_shared(&self, message: i64) -> Option<Action> {
        let state = &self.records.shared;
        let (room, row) = state.message(message)?;
        Some(match state.category {
            Category::Images => Action::Files(FileAction::Preview(message, None)),
            Category::Files if self.download_phase(message, None) == Phase::Idle => {
                Action::Files(FileAction::Download(message, None))
            }
            Category::Files => Action::Files(FileAction::Activate(message, None)),
            Category::Links => match first_link(row) {
                Some(link) => Action::Link(link),
                None => Action::Open(room, Some(message)),
            },
        })
    }

    fn shared_menu(&self, message: i64) -> Vec<Entry> {
        let state = &self.records.shared;
        let Some((room, row)) = state.message(message) else {
            return Vec::new();
        };
        let copy = |label, text| Entry::plain(label, Action::Chat(chat::ChatAction::Copy(text)));
        let mut entries = Vec::new();
        let link = first_link(row).filter(|_| state.category == Category::Links);
        if let Some(link) = link {
            entries.push(Entry::plain("打开链接", Action::Link(link.clone())));
            entries.push(copy("复制链接", link));
        }
        if state.category == Category::Images {
            let open = Action::Files(FileAction::Preview(message, None));
            entries.push(Entry::plain("查看图片", open));
        }
        if state.category != Category::Links {
            let save = Action::Files(FileAction::Download(message, None));
            entries.push(Entry::plain("另存为", save));
            if state.category == Category::Files {
                let save = Action::Files(FileAction::DownloadAndOpen(message));
                entries.push(Entry::plain("保存并打开", save));
            }
            entries.extend(self.download_menu(DownloadSource {
                conversation: room,
                message,
                item: None,
            }));
        }
        let open = Action::Open(room, Some(message));
        entries.push(Entry::plain("定位到聊天位置", open));
        let text = string(&row["text"]);
        if !text.is_empty() {
            entries.push(copy("复制", text.into()));
        }
        entries
    }

    pub(crate) fn shared_rows(&self) -> Rows {
        let rows = self.records.shared.rows.iter();
        Rows {
            scroll: LIST,
            search: "",
            ids: rows.map(|row| row_id(id(row))).collect(),
        }
    }

    pub(super) fn shared_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.records.shared;
        let sizes = &kit.metrics().dialog;
        let tabs = kit.tabs(
            Category::ALL
                .map(|tab| (tab.label(), SharedAction::Tab(tab).into()))
                .into(),
            state.category as usize,
        );
        let status = (!state.error.is_empty())
            .then(|| container(kit.muted(state.error.as_str(), Size::Body)).padding([24, 0]));
        let list: Ui<'_> = if !state.rows.is_empty() {
            let rows = match state.category {
                Category::Images => self.shared_images(),
                Category::Files => self.shared_list(Self::shared_file),
                Category::Links => self.shared_list(Self::shared_link),
            };
            let turn = state.turn;
            kit.scroll(rows)
                .id(LIST)
                .initial_y(state.above)
                .on_scroll(move |place| SharedAction::Scrolled(turn, place).into())
                .width(Fill)
                .height(Fill)
                .into()
        } else if state.loading {
            container(kit.loading("正在加载…")).center(Fill).into()
        } else if status.is_some() {
            container(column![]).height(Fill).into()
        } else {
            let glyph = Some(state.category.glyph());
            kit.empty_state(glyph, state.category.empty(), "", Vec::new())
        };
        let more = (state.more && !state.loading).then(|| {
            let label = if state.error.is_empty() {
                "加载更早的记录"
            } else {
                "重新加载"
            };
            let more = kit.button(label, Look::Plain);
            container(more.on_press(SharedAction::More.into())).center_x(Fill)
        });
        let body = column![tabs]
            .push(status)
            .push(container(list).height(Fill))
            .push(more);
        let title = name(find(&self.data.conversations, state.room));
        kit.dialog_box(
            column![
                kit.dialog_title(format!("共享内容 · {title}"), None),
                kit.dialog_body(body).height(Fill)
            ],
            f32::from(sizes.wide_width),
            HEIGHT,
        )
    }

    fn shared_list<'a>(&'a self, row: fn(&'a Self, &'a Value, f32) -> Ui<'a>) -> Ui<'a> {
        let width = self.shared_width();
        let rows = self.records.shared.rows.iter().enumerate();
        let height = match self.records.shared.category {
            Category::Links => LINK_ROW,
            _ => f32::from(self.kit().metrics().list.file_row_height) + 8.,
        };
        column(rows.map(|(index, message)| {
            let id = id(message);
            let line = press(row(self, message, width))
                .width(Fill)
                .height(height)
                .on_press(SharedAction::Select(id).into())
                .on_double(SharedAction::Activate(id).into())
                .on_enter(SharedAction::Activate(id).into())
                .on_context(move |spot| SharedAction::Menu(id, spot).into());
            self.list_row(line, row_id(id), index == 0).into()
        }))
        .into()
    }

    fn shared_source(&self, message: &Value) -> String {
        let time = excerpt::time(number(&message["timestamp"]));
        format!("{} · {time}", name(message))
    }

    fn shared_file<'a>(&'a self, message: &'a Value, _: f32) -> Ui<'a> {
        let file = &message["attachment"];
        let phase = self.download_phase(id(message), None);
        let size = number(&file["size"]).max(0) as u64;
        let mut about = transfer_label(&phase, size);
        if about.is_empty() {
            about = size_text(size, 1);
        }
        let about = format!("{about} · {}", self.shared_source(message));
        let filename = string(&file["filename"]);
        let row = file_row(self.kit(), filename.into(), about, phase, false);
        self.kit()
            .tooltip(container(row).padding(Padding::from([4, 10])), filename)
    }

    fn shared_link<'a>(&'a self, message: &'a Value, width: f32) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let url = first_link(message).unwrap_or_default();
        let room = width - 72. - GUTTER;
        let badge = container(kit.glyph(icon!("link"), 22, rgb(c.text_secondary)))
            .center(42)
            .style(move |_| container::background(rgb(c.subtle)).border(border::rounded(10)));
        let font = kit.regular_font();
        let title = kit.elide(host(&url), Size::Body, kit.semibold_font(), room);
        let address = kit.elide_middle(&url, Size::Body, font, room);
        let source = kit.elide(&self.shared_source(message), Size::Body, font, room);
        let labels = column![
            container(kit.semibold(title, Size::Body).color(rgb(c.text))).center_y(20),
            container(kit.tinted(address, Size::Body, c.link)).center_y(18),
            container(kit.secondary(source, Size::Body)).center_y(20),
        ];
        row![
            container(badge).center_y(Fill),
            container(labels).padding(Padding::ZERO.top(7))
        ]
        .spacing(10)
        .padding(Padding::ZERO.left(10))
        .into()
    }

    fn shared_images(&self) -> Ui<'_> {
        let kit = self.kit();
        let secondary = rgb(kit.colors().text_secondary);
        let (columns, side) = grid(self.shared_width() - GUTTER);
        let mut page = column![];
        for images in self.records.shared.days() {
            let label = day(&images[0]).format("%Y-%m-%d").to_string();
            let heading = kit.semibold(label, Size::Body).color(secondary);
            page = page.push(container(heading).center_y(DAY).padding([0, 6]));
            for line in images.chunks(columns) {
                page = page.push(row(line.iter().map(|image| self.shared_image(image, side))));
            }
        }
        page.into()
    }

    fn shared_image<'a>(&'a self, message: &'a Value, side: f32) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let id = id(message);
        let inner = side - 4.;
        let shown: Ui<'_> = match self.records.shared.tiles.get(&id) {
            Some(tile) => image(tile.clone()).width(inner).height(inner).into(),
            None => container(kit.glyph(icon!("image"), 24, rgb(c.text_muted)))
                .center(inner)
                .style(move |_| container::background(rgb(c.subtle)))
                .into(),
        };
        let selected = self.people.current.as_ref() == Some(&row_id(id));
        let ring = selected.then(|| {
            container(column![])
                .width(inner)
                .height(inner)
                .style(move |_| {
                    container::Style::default().border(border::width(2).color(rgb(c.focus)))
                })
        });
        let tile = press(container(stack![shown].push(ring)).center(side))
            .on_press(SharedAction::Activate(id).into())
            .on_context(move |spot| SharedAction::Menu(id, spot).into());
        let first = self.records.shared.rows.first() == Some(message);
        let tile = self.list_row(tile, row_id(id), first);
        kit.tooltip(tile, string(&message["attachment"]["filename"]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(id: i64) -> Value {
        json!({"id":id,"conversation":7,"text":format!("见 https://example.org/{id}")})
    }

    fn opened(category: Category) -> Shared {
        let mut state = Shared {
            room: 7,
            category,
            ..Shared::default()
        };
        state.restart();
        state.loading = true;
        state
    }

    fn ids(state: &Shared) -> Vec<i64> {
        state.rows.iter().map(id).collect()
    }

    #[test]
    fn changes_during_loading_are_applied_to_the_page() {
        let mut state = opened(Category::Links);
        state.add(link(9));
        state.update(&json!({"id":4,"conversation":7,"deleted":true}));
        let mut edited = link(5);
        edited["edited_at"] = 1.into();
        state.update(&edited);
        let page = json!({"messages":[link(4),link(5),link(6)],"has_more":true});
        state.receive(state.turn, Ok(page));
        assert_eq!(ids(&state), [9, 6, 5]);
        assert_eq!(state.rows[2]["edited_at"], 1);
        assert_eq!(state.before, 4);
    }

    #[test]
    fn shared_position_survives_a_preview_but_not_a_new_category_or_dialog() {
        let mut app = App::default();
        let _ = app.open_shared(7, Category::Images);
        let turn = app.records.shared.turn;
        let place = Place {
            above: 410.,
            below: 90.,
        };
        let _ = app.shared_update(SharedAction::Scrolled(turn, place));
        app.push_dialog(Dialog::Preview);
        app.pop_dialog();
        assert_eq!(app.records.shared.above, 410.);
        let _ = app.shared_update(SharedAction::Tab(Category::Files));
        let _ = app.shared_update(SharedAction::Scrolled(turn, place));
        assert_eq!(app.records.shared.above, 0.);
        let turn = app.records.shared.turn;
        let _ = app.shared_update(SharedAction::Scrolled(turn, place));
        app.close_shared();
        let _ = app.open_shared(7, Category::Files);
        let _ = app.shared_update(SharedAction::Scrolled(turn, place));
        assert_eq!(app.records.shared.above, 0.);
    }

    #[test]
    fn older_pages_are_appended_without_repeats() {
        let mut state = opened(Category::Links);
        state.receive(
            state.turn,
            Ok(json!({"messages":[link(8)],"has_more":true})),
        );
        state.loading = true;
        let page = json!({"messages":[link(8),link(3)],"has_more":false});
        state.receive(state.turn, Ok(page));
        assert_eq!(ids(&state), [8, 3]);
        assert!(!state.more);
        state.receive(state.turn - 1, Ok(json!({"messages":[link(1)]})));
        assert_eq!(state.rows.len(), 2);
    }

    #[test]
    fn live_messages_join_at_the_top_and_leave_when_they_stop_matching() {
        let mut state = opened(Category::Links);
        state.receive(state.turn, Ok(json!({"messages":[link(5)]})));
        state.add(link(6));
        state.add(json!({"id":7,"conversation":7,"text":"没有链接"}));
        state.add(link(2));
        assert_eq!(ids(&state), [6, 5]);
        state.update(&json!({"id":6,"edited_at":1,"text":"改掉了"}));
        assert_eq!(ids(&state), [5]);
    }

    #[test]
    fn categories_exclude_voice_and_deleted_messages() {
        let file = |kind: &str| json!({"attachment":{"media_type":kind}});
        assert!(Category::Images.matches(&file("image/png")));
        assert!(Category::Files.matches(&file("text/plain")));
        assert!(!Category::Files.matches(&file("image/png")));
        let voice = json!({"attachment":{"media_type":"audio/ogg","voice":{}}});
        assert!(!Category::Files.matches(&voice));
        assert!(!Category::Links.matches(&json!({"text":"http://a","deleted":true})));
    }

    #[test]
    fn only_pictures_in_view_are_loaded() {
        let mut state = opened(Category::Images);
        let picture = |id: i64| json!({"id":id,"attachment":{"media_type":"image/png"}});
        state.rows = (1..=20).rev().map(picture).collect();
        let (columns, side) = grid(500.);
        assert_eq!((columns, side), (4, 125.));
        assert_eq!(state.visible(500., 100.), [20, 19, 18, 17]);
        state.above = DAY + side;
        assert_eq!(state.visible(500., 100.), [16, 15, 14, 13]);
    }

    #[test]
    fn hosts_are_taken_from_links() {
        assert_eq!(host("https://user@example.org:8080/a?b"), "example.org");
        assert_eq!(host("https://example.org?b"), "example.org");
        assert_eq!(host("mailto:a"), "链接");
    }

    #[test]
    fn the_square_skips_transparent_borders() {
        let mut pixels = vec![0; 8 * 4 * 4];
        for y in 1..3 {
            for x in 0..8 {
                pixels[(y * 8 + x) * 4 + 3] = 255;
            }
        }
        let tile = square(&Handle::from_rgba(8, 4, pixels)).unwrap();
        let Handle::Rgba { width, pixels, .. } = tile else {
            panic!("应为像素图片");
        };
        assert_eq!(width, 2);
        assert!(pixels.chunks(4).all(|pixel| pixel[3] == 255));
    }
}
