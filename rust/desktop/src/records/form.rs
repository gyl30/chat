//! 发起投票。
use super::{RecordAction, locate};
use crate::{
    appearance::rgb,
    kit::{Kit, Look, Size, icon, press},
    view::{Ui, margins},
    *,
};
use chat_client::Refusal;
use iced::{
    Center, Fill, Padding, Pixels, border,
    widget::{
        column, container, mouse_area, row, space,
        text::LineHeight,
        text_editor::{self, Content},
        text_input,
    },
};

const MAX_OPTIONS: usize = 10;
const AREA: &str = "poll-form";
const FIELD: f32 = 24.;
const EMPTY_EDITOR: f32 = 30.;
const QUESTION: Limit = Limit {
    most: 256,
    warn: 80,
};
const OPTION: Limit = Limit { most: 80, warn: 25 };
const EXPLANATION: Limit = Limit {
    most: 200,
    warn: 60,
};

struct Limit {
    most: usize,
    warn: usize,
}

impl Limit {
    fn exceeded(&self, text: &str) -> bool {
        length(text) > self.most
    }

    /// 快到上限时显示的剩余字数，超出后为负数。
    fn remaining(&self, text: &str) -> String {
        let used = length(text);
        if used > self.most {
            format!("−{}", used - self.most)
        } else if self.most - used < self.warn {
            (self.most - used).to_string()
        } else {
            String::new()
        }
    }
}

fn length(text: &str) -> usize {
    text.trim().chars().count()
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

pub(crate) struct PollForm {
    question: Content,
    /// 末尾始终有一个空行供继续填写，除非已达到上限。
    options: Vec<String>,
    explanation: Content,
    named: bool,
    multiple: bool,
    quiz: bool,
    correct: Option<usize>,
    pub dragging: Option<usize>,
    /// 已发出但尚未得到明确答复的创建请求，重试时必须沿用同一个编号。
    request: Option<Value>,
    sending: bool,
    feedback: String,
}

impl Default for PollForm {
    fn default() -> Self {
        Self {
            question: Content::new(),
            options: vec![String::new()],
            explanation: Content::new(),
            named: false,
            multiple: false,
            quiz: false,
            correct: None,
            dragging: None,
            request: None,
            sending: false,
            feedback: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum FormAction {
    Question(text_editor::Action),
    Explanation(text_editor::Action),
    Option(usize, String),
    /// 在选项中按下回车。
    Next(usize),
    Remove(usize),
    Correct(usize),
    Drag(usize),
    /// 拖动时指针在某一行内的纵向位置。
    Over(usize, f32),
    Named,
    Multiple,
    Quiz,
    Submit,
    Created(i64, Result<(), Refusal>),
    /// 确认放弃后关闭。
    Discard,
}

/// 校验失败的原因和应当获得焦点的位置。
struct Problem {
    text: String,
    focus: Option<String>,
}

fn option_id(index: usize) -> String {
    format!("poll-option-{index}")
}

impl PollForm {
    fn trim_options(&mut self) {
        while let [.., before, last] = &self.options[..]
            && blank(before)
            && blank(last)
        {
            self.options.pop();
        }
        if self.options.len() < MAX_OPTIONS && self.options.last().is_none_or(|last| !blank(last)) {
            self.options.push(String::new());
        }
        self.correct = self.correct.filter(|&index| index < self.options.len());
    }

    fn remove(&mut self, index: usize) -> usize {
        self.options.remove(index);
        self.correct = self
            .correct
            .filter(|&chosen| chosen != index)
            .map(|chosen| if chosen > index { chosen - 1 } else { chosen });
        self.trim_options();
        index.min(self.options.len() - 1)
    }

    /// 指针越过另一行的中线后与它交换位置，空行不参与。
    fn drag_over(&mut self, target: usize, ratio: f32) {
        let Some(from) = self.dragging else { return };
        let filled = |index: usize| self.options.get(index).is_some_and(|text| !blank(text));
        let crossed = (target < from && ratio <= 0.5) || (target > from && ratio >= 0.5);
        if !crossed || !filled(from) || !filled(target) {
            return;
        }
        let label = self.options.remove(from);
        self.options.insert(target, label);
        self.correct = self.correct.map(|chosen| match chosen {
            chosen if chosen == from => target,
            chosen if from < chosen && chosen <= target => chosen - 1,
            chosen if target <= chosen && chosen < from => chosen + 1,
            chosen => chosen,
        });
        self.dragging = Some(target);
    }

    fn labels(&self) -> Vec<&str> {
        self.options
            .iter()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect()
    }

    fn read(&self, room: i64) -> Result<Value, Problem> {
        let labels = self.labels();
        let question = self.question.text();
        let question = question.trim();
        let explanation = self.explanation.text();
        let explanation = if self.quiz { explanation.trim() } else { "" };
        let correct = self
            .correct
            .filter(|&index| self.quiz && !blank(&self.options[index]))
            .map_or(0, |index| {
                1 + self.options[..index]
                    .iter()
                    .filter(|text| !blank(text))
                    .count()
            });
        let duplicate = (1..labels.len()).any(|i| labels[..i].contains(&labels[i]));
        let few = (labels.len() < 2).then(|| option_id(labels.len().min(self.options.len() - 1)));
        let fail = |text: String, focus: Option<&str>| {
            Err(Problem {
                text,
                focus: focus.map(str::to_owned).or(few.clone()),
            })
        };
        if question.is_empty() {
            return fail("请输入问题。".into(), Some("poll-question"));
        }
        if QUESTION.exceeded(question) {
            let text = format!("问题最多 {} 个字。", QUESTION.most);
            return fail(text, Some("poll-question"));
        }
        if labels.iter().any(|label| OPTION.exceeded(label)) {
            return fail(format!("每个选项最多 {} 个字。", OPTION.most), None);
        }
        if labels.len() < 2 {
            return fail("请至少填写两个选项。".into(), None);
        }
        if duplicate {
            return fail("选项不能重复。".into(), None);
        }
        if self.quiz && correct == 0 {
            return fail("请选择正确答案。".into(), None);
        }
        if EXPLANATION.exceeded(explanation) {
            let text = format!("解析最多 {} 个字。", EXPLANATION.most);
            return fail(text, Some("poll-explanation"));
        }
        Ok(
            json!({"conversation":room,"text":question,"poll_options":labels,
            "poll_settings":{"anonymous":!self.named,"multiple":self.multiple,
                "correct":correct,"explanation":explanation}}),
        )
    }

    fn untouched(&self) -> bool {
        self.question.is_empty() && self.labels().is_empty() && self.explanation.is_empty()
    }

    fn state(&self, available: bool) -> &str {
        if !self.feedback.is_empty() {
            &self.feedback
        } else if self.sending {
            "正在创建投票…"
        } else if self.request.is_some() && available {
            "创建结果尚未确认，可重试原请求"
        } else if self.request.is_some() {
            "创建结果尚未确认，恢复发送权限后可重试"
        } else if !available {
            "当前无法发起投票，已保留输入"
        } else {
            ""
        }
    }
}

fn act(action: FormAction) -> Action {
    Action::Record(RecordAction::Form(action))
}

impl App {
    pub(crate) fn can_publish_poll(&self) -> bool {
        let room = self.timeline.id;
        self.data.permissions_synced
            && self.can_post_to(room)
            && matches!(self.access(room), Access::Group | Access::ChannelOwner)
    }

    pub(super) fn open_poll_form(&mut self) -> Task<Action> {
        self.records.form = PollForm::default();
        self.push_dialog(Dialog::Poll);
        operation::focus("poll-question")
    }

    /// 表单中还有内容时先询问，返回 false 表示暂不关闭。
    pub(super) fn may_leave_poll(&mut self) -> bool {
        let form = &self.records.form;
        let confirm = if form.sending {
            return false;
        } else if form.request.is_some() {
            [
                "关闭投票表单",
                "这次创建尚未确认，投票可能已经发送。",
                "关闭",
            ]
        } else if form.untouched() {
            return true;
        } else {
            ["放弃投票草稿", "关闭后将丢弃已填写的问题和选项。", "放弃"]
        };
        let [title, text, verb] = confirm;
        self.push_dialog(Dialog::Confirm(Confirm::new(
            title,
            text,
            verb,
            act(FormAction::Discard),
        )));
        false
    }

    pub(super) fn form_update(&mut self, action: FormAction) -> Task<Action> {
        let form = &mut self.records.form;
        if form.request.is_some()
            && !matches!(
                action,
                FormAction::Submit | FormAction::Created(..) | FormAction::Discard
            )
        {
            return Task::none();
        }
        // 删除或收起尾部空行后，上一帧的控件仍可能发来事件。
        if let FormAction::Remove(index)
        | FormAction::Next(index)
        | FormAction::Drag(index)
        | FormAction::Correct(index) = action
            && index >= form.options.len()
        {
            return Task::none();
        }
        if !matches!(action, FormAction::Created(..)) {
            form.feedback.clear();
        }
        match action {
            FormAction::Question(change) => form.question.perform(change),
            FormAction::Explanation(change) => form.explanation.perform(change),
            FormAction::Option(index, text) => {
                if let Some(option) = form.options.get_mut(index) {
                    *option = text;
                    form.trim_options();
                }
                if index >= form.options.len() {
                    return operation::focus(option_id(form.options.len() - 1));
                }
            }
            FormAction::Next(index) => {
                let next = if index + 1 < form.options.len() {
                    option_id(index + 1)
                } else {
                    "poll-submit".into()
                };
                return operation::focus(next);
            }
            FormAction::Remove(index) => {
                return operation::focus(option_id(form.remove(index)));
            }
            FormAction::Correct(index) => form.correct = Some(index),
            FormAction::Drag(index) => form.dragging = Some(index),
            FormAction::Over(index, ratio) => form.drag_over(index, ratio),
            FormAction::Named => form.named = !form.named,
            FormAction::Multiple => {
                form.multiple = !form.multiple;
                form.quiz &= !form.multiple;
            }
            FormAction::Quiz => {
                form.quiz = !form.quiz;
                form.multiple &= !form.quiz;
            }
            FormAction::Submit => return self.create_poll(),
            FormAction::Created(id, result) => return self.poll_created(id, result),
            FormAction::Discard => return self.leave_poll(),
        }
        Task::none()
    }

    fn leave_poll(&mut self) -> Task<Action> {
        self.records.form = PollForm::default();
        self.dialogs.retain(|open| *open != Dialog::Poll);
        self.close_top()
    }

    fn create_poll(&mut self) -> Task<Action> {
        if !self.can_publish_poll() || self.records.form.sending {
            return Task::none();
        }
        let params = match &self.records.form.request {
            Some(params) => params.clone(),
            None => match self.records.form.read(self.timeline.id) {
                Ok(mut params) => {
                    params["client_id"] = chat_client::new_client_id().into();
                    params
                }
                Err(problem) => {
                    self.fail(problem.text);
                    let Some(target) = problem.focus else {
                        return locate::reveal(AREA, "poll-options");
                    };
                    return Task::batch([
                        locate::reveal(AREA, format!("{target}-row")),
                        operation::focus(target),
                    ]);
                }
            },
        };
        let id = number(&params["client_id"]);
        let (reply, result) = tokio::sync::oneshot::channel();
        if !self.submit(Command::Request("send_message", params.clone(), reply)) {
            return Task::none();
        }
        self.records.form.request = Some(params);
        self.records.form.sending = true;
        Task::perform(result, move |result| {
            let result = result.unwrap_or_else(|_| Err("连接已断开".into()));
            act(FormAction::Created(id, result.map(|_| ())))
        })
    }

    fn poll_created(&mut self, id: i64, result: Result<(), Refusal>) -> Task<Action> {
        let form = &mut self.records.form;
        if form.request.as_ref().map(|params| &params["client_id"]) != Some(&id.into()) {
            return Task::none();
        }
        form.sending = false;
        match result {
            Ok(()) => {
                let task = self.leave_poll();
                self.go_latest();
                return task;
            }
            Err(refusal) if refusal.definite() => {
                form.request = None;
                form.feedback = refusal.reason;
            }
            Err(refusal) => {
                form.feedback = format!("{}。创建结果尚未确认，可重试原请求。", refusal.reason);
            }
        }
        Task::none()
    }

    pub(crate) fn poll_form(&self) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().poll;
        let form = &self.records.form;
        let editable = form.request.is_none();
        let available = self.can_publish_poll();
        let gap = |height: u16| space::vertical().height(f32::from(height));
        let set = |action: FormAction| editable.then(|| act(action));

        let mut options = column![];
        for index in 0..form.options.len() {
            options = options.push(self.option_row(index, editable));
        }
        let left = MAX_OPTIONS - form.labels().len();
        let remaining = if left > 0 {
            format!("你还可以添加 {left} 个选项。")
        } else {
            "已达到选项数量上限。".into()
        };
        let mut body = column![
            self.poll_section("问题", QUESTION, Some(&form.question)),
            self.poll_editor("poll-question", "请输入问题", &form.question, editable),
            gap(sizes.section_gap),
            self.poll_band(String::new()),
            self.poll_section("投票选项", QUESTION, None),
            container(options).id("poll-options"),
            self.poll_band(remaining),
            self.poll_section("设置", QUESTION, None),
            kit.setting_row(
                icon!("eye"),
                c.tile_blue,
                "显示投票人",
                "在每个选项上显示投票人的名字。",
                form.named,
                set(FormAction::Named),
            ),
            kit.setting_row(
                icon!("list-checks"),
                c.tile_orange,
                "允许多选",
                "投票人可以选择多个选项。",
                form.multiple,
                set(FormAction::Multiple),
            ),
            kit.setting_row(
                icon!("circle-check"),
                c.tile_green,
                "设置正确答案",
                "标记一个正确选项，投票后不能更改。",
                form.quiz,
                set(FormAction::Quiz),
            ),
        ];
        if form.quiz {
            body = body.extend([
                gap(sizes.setting_gap).into(),
                self.poll_band(String::new()),
                self.poll_section("解析", EXPLANATION, Some(&form.explanation)),
                self.poll_editor(
                    "poll-explanation",
                    "添加说明（可选）",
                    &form.explanation,
                    editable,
                ),
                gap(sizes.setting_gap).into(),
                self.poll_band("选错答案的用户会看到这段说明，适合用于讲解。".into()),
            ]);
        }
        let state = form.state(available);
        let feedback = (!state.is_empty()).then(|| {
            container(kit.secondary(state, Size::Body)).padding(margins(sizes.feedback_margins))
        });
        let retry = form.request.is_some() && !form.sending;
        let footer = row![
            space::horizontal(),
            kit.button("取消", Look::Footer)
                .on_press_maybe((!form.sending).then_some(Action::Close)),
            kit.button(if retry { "重试创建" } else { "创建" }, Look::Footer)
                .id("poll-submit")
                .on_press_maybe((available && !form.sending).then(|| act(FormAction::Submit)))
        ]
        .spacing(f32::from(sizes.actions_spacing))
        .padding(margins(sizes.actions_margins));
        let edge = kit
            .groove()
            .unwrap_or_else(|| rgb(c.border_strong).scale_alpha(0.2));
        let line = container(space::horizontal())
            .width(Fill)
            .height(1)
            .style(move |_| container::background(edge));
        let content = column![
            kit.dialog_title("发起投票", None),
            kit.scroll(body).id(AREA).height(Fill)
        ]
        .push(feedback)
        .push(line)
        .push(footer)
        .padding(margins(sizes.form_margins));
        kit.dialog_box(
            content,
            f32::from(kit.metrics().dialog.narrow_width),
            self.list_height(),
        )
    }

    fn poll_section<'a>(&self, title: &'a str, limit: Limit, content: Option<&Content>) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let text = content.map(Content::text).unwrap_or_default();
        let ink = if limit.exceeded(&text) {
            c.danger
        } else {
            c.text_secondary
        };
        container(row![
            kit.semibold(title, Size::Body)
                .line_height(LineHeight::Absolute(Pixels(Kit::wrapped_line(
                    kit.px(Size::Body)
                ))))
                .color(kit.heading_ink(c.accent))
                .width(Fill),
            kit.tinted(limit.remaining(&text), Size::Meta, ink)
        ])
        .padding(margins(kit.metrics().poll.question_margins))
        .into()
    }

    /// 分隔带。没有文字时只是一条 10 像素高的色带。
    fn poll_band<'a>(&self, text: String) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let groove = kit.groove();
        let line = move |color| {
            container(space::horizontal())
                .width(Fill)
                .height(1)
                .style(move |_| container::background(color))
        };
        let band = if text.is_empty() {
            if let Some(groove) = groove {
                return container(column![line(groove), line(iced::Color::WHITE)].spacing(2))
                    .padding([6, 12])
                    .into();
            }
            container(space::horizontal()).height(10)
        } else {
            container(kit.secondary(text, Size::Meta)).padding(Padding {
                top: 9.,
                right: 22.,
                bottom: 12.,
                left: 25.,
            })
        };
        match groove {
            Some(groove) => column![line(groove), band, line(iced::Color::WHITE)].into(),
            None => band
                .width(Fill)
                .style(move |_| container::background(rgb(c.subtle)))
                .into(),
        }
    }

    fn poll_editor<'a>(
        &self,
        id: &'static str,
        placeholder: &'a str,
        content: &'a Content,
        editable: bool,
    ) -> Ui<'a> {
        let kit = self.kit();
        let boxed = kit.groove().is_some();
        let size = if boxed { Size::Body } else { Size::Title };
        let line = kit.line(size);
        let extra = f32::from(kit.metrics().poll.edit_padding);
        let quiz = id == "poll-explanation";
        let single = line + extra;
        let minimum = if content.is_empty() {
            EMPTY_EDITOR
        } else {
            single
        };
        let heights = [minimum, single + line * 3.];
        let make = move |editor: iced::widget::TextEditor<'a, _, _>| {
            let editor = editor
                .id(id)
                .size(kit.px(size))
                .line_height(LineHeight::Absolute(Pixels(line)));
            if !editable {
                editor
            } else if quiz {
                editor.on_action(|change| act(FormAction::Explanation(change)))
            } else {
                editor.on_action(|change| act(FormAction::Question(change)))
            }
        };
        let editor = if boxed {
            kit.area_frame(
                placeholder,
                content,
                heights,
                Padding::from([(minimum - line) / 2., 7.]),
                make,
                move |hovered, focused| kit.area_face(hovered, focused),
            )
        } else {
            kit.area_line(
                placeholder,
                content,
                heights,
                Padding::from([4, 2]),
                quiz,
                make,
            )
        };
        container(editor)
            .id(format!("{id}-row"))
            .padding(margins(kit.metrics().poll.option_margins))
            .into()
    }

    fn option_row(&self, index: usize, editable: bool) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().poll;
        let form = &self.records.form;
        let text = form.options[index].as_str();
        let filled = !blank(text);
        let set = |action: FormAction| editable.then(|| act(action));
        let side = f32::from(sizes.handle);
        let handle: Ui<'_> = if form.quiz && filled {
            let radio = kit.radio(
                "",
                form.correct == Some(index),
                set(FormAction::Correct(index)),
            );
            kit.tooltip(
                container(radio).width(f32::from(sizes.correct_width)),
                "设为正确答案",
            )
        } else if filled {
            let grip = container(kit.glyph(icon!("menu"), 20, rgb(c.text_muted))).center(side);
            let mut area =
                mouse_area(grip).interaction(iced::mouse::Interaction::ResizingVertically);
            if editable {
                area = area.on_press(act(FormAction::Drag(index)));
            }
            kit.tooltip(area, "拖动调整顺序")
        } else {
            let badge = f32::from(sizes.add_badge);
            let plus = container(kit.glyph(icon!("plus"), 16, rgb(c.on_accent)))
                .center(badge)
                .style(move |_| {
                    container::background(rgb(c.accent)).border(border::rounded(badge / 2.))
                });
            container(plus).center(side).into()
        };
        let boxed = kit.groove().is_some();
        let field: Ui<'_> = if boxed {
            let mut field = kit.input("添加一个选项…", text).id(option_id(index));
            if editable {
                field = field
                    .on_input(move |text| act(FormAction::Option(index, text)))
                    .on_submit(act(FormAction::Next(index)));
            }
            field.into()
        } else {
            let line = kit.line(Size::Title);
            let mut field = text_input("添加一个选项…", text)
                .id(option_id(index))
                .font(kit.regular_font())
                .size(kit.px(Size::Title))
                .line_height(LineHeight::Absolute(Pixels(line)))
                .padding(Padding::from([(FIELD - line) / 2., 0.]).left(2))
                .style(move |theme, status| text_input::Style {
                    background: iced::Color::TRANSPARENT.into(),
                    border: border::rounded(0),
                    placeholder: rgb(c.text_muted),
                    value: rgb(if editable { c.text } else { c.text_muted }),
                    ..text_input::default(theme, status)
                });
            if editable {
                field = field
                    .on_input(move |text| act(FormAction::Option(index, text)))
                    .on_submit(act(FormAction::Next(index)));
            }
            field.into()
        };
        let mut content = row![handle, field]
            .spacing(f32::from(sizes.solution_line_spacing))
            .align_y(Center);
        let warning = OPTION.remaining(text);
        if !warning.is_empty() {
            content = content.push(kit.secondary(warning, Size::Meta));
        }
        if filled {
            let icon = kit.glyph(icon!("close"), sizes.remove_icon, rgb(c.text_secondary));
            let remove = press(container(icon).center(f32::from(sizes.remove_icon + 6)))
                .on_press_maybe(set(FormAction::Remove(index)))
                .look(kit, Look::Compose)
                .skip_focus();
            if boxed {
                content = content.push(space::horizontal().width(7));
            }
            content = content.push(kit.tooltip(remove, "删除选项"));
        }
        let [left, top, right, bottom] = sizes.solution_line_margins.map(f32::from);
        // 细线样式的空行比填好的行高一些，与 Qt 相同。
        let (field, tail) = match (boxed, filled) {
            // 经典主题由带边框的 QLineEdit 和拖柄中较高者决定行高。
            (true, filled) => (
                (f32::from(kit.metrics().control.input) + 2.).max(side + 1.),
                if filled { 7. } else { 21. },
            ),
            (false, true) => (FIELD, 2.),
            (false, false) => (FIELD + 6., 2.),
        };
        let height = top + bottom + field;
        let mut body = column![
            container(content)
                .padding(Padding::ZERO.left(left).right(right + tail))
                .center_y(height)
        ];
        if !boxed {
            let underline = container(space::horizontal())
                .width(Fill)
                .height(1)
                .style(move |_| container::background(rgb(c.border_strong).scale_alpha(0.25)));
            body = body.push(underline);
        }
        let inset = container(body)
            .id(format!("{}-row", option_id(index)))
            .padding(margins(sizes.solution_margins));
        if form.dragging.is_none() {
            return inset.into();
        }
        mouse_area(inset)
            .on_move(move |point| act(FormAction::Over(index, point.y / height)))
            .interaction(iced::mouse::Interaction::ResizingVertically)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(question: &str, options: &[&str]) -> PollForm {
        let mut form = PollForm {
            question: Content::with_text(question),
            options: options.iter().map(|text| text.to_string()).collect(),
            ..PollForm::default()
        };
        form.trim_options();
        form
    }

    fn problem(form: &PollForm) -> (String, Option<String>) {
        let problem = form.read(7).unwrap_err();
        (problem.text, problem.focus)
    }

    #[test]
    fn an_empty_row_follows_the_options_until_the_limit() {
        let mut poll = form("", &[]);
        assert_eq!(poll.options, [""]);
        poll.options[0] = "甲".into();
        poll.trim_options();
        assert_eq!(poll.options, ["甲", ""]);
        poll.options[1] = "乙".into();
        poll.trim_options();
        poll.options[1].clear();
        poll.trim_options();
        assert_eq!(poll.options, ["甲", ""]);
        let full: Vec<_> = (0..10).map(|n| n.to_string()).collect();
        let mut poll = form("", &full.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(poll.options.len(), 10);
        assert_eq!(poll.remove(9), 9);
        assert_eq!(poll.options[9], "");
    }

    #[test]
    fn counters_appear_near_the_limit() {
        assert_eq!(OPTION.remaining(&"字".repeat(55)), "");
        assert_eq!(OPTION.remaining(&format!(" {} ", "字".repeat(56))), "24");
        assert_eq!(OPTION.remaining(&"😀".repeat(80)), "0");
        assert_eq!(OPTION.remaining(&"字".repeat(83)), "−3");
    }

    #[test]
    fn quiz_follows_reordered_answers_and_preserves_punctuation() {
        let mut poll = form(" 时间？ ", &["周一，9:00", "周三", "周五, 13:00 | 14:00"]);
        poll.quiz = true;
        assert_eq!(problem(&poll).0, "请选择正确答案。");
        poll.correct = Some(2);
        poll.dragging = Some(2);
        poll.drag_over(1, 0.4);
        assert_eq!(poll.remove(0), 0);
        assert_eq!(
            poll.read(7).ok().unwrap(),
            json!({
                "conversation":7, "text":"时间？", "poll_options":["周五, 13:00 | 14:00","周三"],
                "poll_settings":{"anonymous":true, "multiple":false,"correct":1,"explanation":""}
            })
        );
        poll.remove(0);
        assert_eq!(poll.correct, None);
    }

    #[test]
    fn problems_name_the_field_to_correct() {
        let field = |name: &str| Some(name.to_owned());
        let poll = form("", &["甲"]);
        assert_eq!(
            problem(&poll),
            ("请输入问题。".into(), field("poll-question"))
        );
        let poll = form("问", &["甲"]);
        let expected = ("请至少填写两个选项。".into(), field("poll-option-1"));
        assert_eq!(problem(&poll), expected);
        let poll = form("问", &["甲", " 甲 "]);
        assert_eq!(problem(&poll), ("选项不能重复。".into(), None));
        let mut poll = form("问", &["甲", "乙"]);
        poll.explanation = Content::with_text(&"字".repeat(201));
        assert!(poll.read(7).is_ok());
        poll.quiz = true;
        poll.correct = Some(0);
        let expected = ("解析最多 200 个字。".into(), field("poll-explanation"));
        assert_eq!(problem(&poll), expected);
    }

    #[test]
    fn dragging_swaps_past_the_middle_of_filled_rows() {
        let mut poll = form("", &["甲", "乙", "丙"]);
        poll.correct = Some(0);
        poll.dragging = Some(0);
        poll.drag_over(1, 0.3);
        assert_eq!(poll.options, ["甲", "乙", "丙", ""]);
        poll.drag_over(2, 0.7);
        assert_eq!(poll.options, ["乙", "丙", "甲", ""]);
        assert_eq!((poll.correct, poll.dragging), (Some(2), Some(2)));
        poll.drag_over(3, 0.9);
        assert_eq!(poll.correct, Some(2));
        poll.drag_over(0, 0.2);
        assert_eq!(poll.options, ["甲", "乙", "丙", ""]);
    }

    #[test]
    fn removed_poll_rows_ignore_queued_events() {
        let mut app = App::default();
        app.records.form = form("问", &["甲", "乙", "丙"]);
        app.records.form.quiz = true;
        let _ = app.form_update(FormAction::Correct(0));
        let _ = app.form_update(FormAction::Remove(2));
        for action in [
            FormAction::Correct(3),
            FormAction::Remove(3),
            FormAction::Drag(3),
        ] {
            let _ = app.form_update(action);
        }
        let poll = &app.records.form;
        assert_eq!(poll.correct, Some(0));
        assert_eq!(poll.dragging, None);
        assert!(poll.read(1).is_ok());
    }

    #[test]
    fn an_unconfirmed_poll_is_retried_with_the_same_number() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.timeline.id = 3;
        let group =
            |muted| crate::updates::listed(json!([{"kind":"group","id":3,"group_muted":muted}]));
        let _ = app.event(group(false));
        let _ = app.update(Action::Show(Dialog::Poll));
        app.records.form = form("几点见？", &["九点", "十点"]);
        let params = json!({"client_id":5});
        app.records.form.request = Some(params.clone());
        app.records.form.sending = true;
        let _ = app.update(Action::Close);
        assert_eq!(app.dialogs, [Dialog::Poll], "发送过程中不能关闭");
        let _ = app.update(act(FormAction::Created(5, Err("连接已断开".into()))));
        let form = &app.records.form;
        assert_eq!(form.request, Some(params));
        assert!(form.state(true).starts_with("连接已断开。创建结果尚未确认"));
        let _ = app.update(act(FormAction::Option(0, "八点".into())));
        assert_eq!(app.records.form.options[0], "九点");
        let refused = Refusal {
            reason: "输入内容不符合要求".into(),
            code: Some(-32602),
        };
        let _ = app.update(act(FormAction::Created(5, Err(refused))));
        assert!(app.records.form.request.is_none());
        let _ = app.event(Event::Offline);
        assert!(!app.can_publish_poll());
        let _ = app.event(Event::Online(1));
        assert!(!app.can_publish_poll());
        let _ = app.event(group(true));
        assert!(!app.can_publish_poll());
        let _ = app.event(group(false));
        assert!(app.can_publish_poll());
        let _ = app.update(Action::Close);
        assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
        let _ = app.update(Action::Accept);
        assert!(app.in_chat() && app.records.form.untouched());
    }
}
