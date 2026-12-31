//! 选择多条消息：点按切换，按住拖动或按 Shift 选择一段。
use super::*;

/// 拖动选择的进度。
#[derive(Default)]
pub(super) struct Picking {
    /// 最近点按的消息，Shift 从它开始选择一段。
    current: i64,
    drag: Option<Drag>,
}

struct Drag {
    start: i64,
    /// 开始拖动之前已选中的消息。
    base: BTreeSet<i64>,
    adding: bool,
}

pub(super) fn copied_text(m: &Value) -> String {
    let file = &m["attachment"];
    if file["voice"].is_object() {
        return chat_client::conversation_preview(m);
    }
    if !file.is_object() {
        return string(&m["text"]).into();
    }
    let kind = if string(&file["media_type"]).starts_with("image/") {
        "图片"
    } else {
        "文件"
    };
    let size = number(&file["size"]) as f64 / 1024.;
    let mut text = format!("{kind}：{}\n{size:.1} KiB", string(&file["filename"]));
    let caption = string(&m["caption"]);
    if !caption.is_empty() {
        text.push('\n');
        text.push_str(caption);
    }
    text
}

impl Timeline {
    pub fn choosing(&self) -> bool {
        !self.selection.is_empty() || self.picking.drag.is_some()
    }

    fn chosen(&self) -> impl Iterator<Item = &Value> {
        self.messages
            .iter()
            .filter(|m| self.selection.contains(&number(&m["id"])))
    }

    pub fn selected_text(&self) -> String {
        self.chosen()
            .map(copied_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 0 表示退出选择，否则从这一条开始选择。
    pub fn choose(&mut self, mid: i64) {
        self.picking = Picking {
            current: mid,
            drag: None,
        };
        self.selection.clear();
        if self.selectable(mid) {
            self.selection.insert(mid);
        }
    }

    fn selectable(&self, id: i64) -> bool {
        let message = find(&self.messages, id);
        !message.is_null() && message["deleted"] != true
    }

    pub fn press_row(&mut self, id: i64, extend: bool) {
        if !self.selectable(id) {
            return;
        }
        let range = extend && self.selectable(self.picking.current);
        if !range {
            self.picking.current = id;
        }
        self.picking.drag = Some(Drag {
            start: self.picking.current,
            base: self.selection.clone(),
            adding: range || !self.selection.contains(&id),
        });
        self.drag_to(id);
    }

    pub fn drag_to(&mut self, id: i64) {
        let Some(drag) = &self.picking.drag else {
            return;
        };
        let range = drag.start.min(id)..=drag.start.max(id);
        let mut selection = drag.base.clone();
        for m in &self.messages {
            let id = number(&m["id"]);
            if !range.contains(&id) || m["deleted"] == true {
                continue;
            }
            if drag.adding {
                selection.insert(id);
            } else {
                selection.remove(&id);
            }
        }
        self.selection = selection;
    }

    pub fn release_row(&mut self) {
        self.picking.drag = None;
    }
}

impl App {
    pub(super) fn can_forward_selection(&self) -> bool {
        self.connected && self.timeline.chosen().all(|m| m["content"] == "message")
    }

    pub(super) fn owns_selection(&self) -> bool {
        self.timeline.chosen().all(|m| m["from"] == self.user)
    }

    pub(super) fn retract_selection(&mut self) {
        let room = self.timeline.id;
        for message in std::mem::take(&mut self.timeline.selection) {
            self.call(
                "delete_message",
                json!({"conversation":room,"message":message}),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline() -> Timeline {
        Timeline {
            messages: (1..=6)
                .map(|n| json!({"id":n,"text":format!("行 {n}"),"deleted":n==4}))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn shift_selects_from_the_last_pressed_message_and_skips_withdrawn_ones() {
        let mut t = timeline();
        t.choose(5);
        t.press_row(2, true);
        t.release_row();
        assert_eq!(t.selected_text(), "行 2\n行 3\n行 5");
        t.press_row(2, false);
        t.release_row();
        assert_eq!(t.selected_text(), "行 3\n行 5");
        t.press_row(4, false);
        assert_eq!(t.selected_text(), "行 3\n行 5");
    }

    #[test]
    fn dragging_adds_or_clears_a_range_and_can_shrink_again() {
        let mut t = timeline();
        t.choose(1);
        t.press_row(3, false);
        t.drag_to(6);
        assert_eq!(t.selection, [1, 3, 5, 6].into());
        t.drag_to(5);
        assert_eq!(t.selection, [1, 3, 5].into());
        t.release_row();
        t.press_row(5, false);
        t.drag_to(1);
        assert!(t.selection.is_empty() && t.choosing());
        t.drag_to(3);
        assert_eq!(t.selection, [1].into());
        t.drag_to(1);
        t.release_row();
        assert!(!t.choosing());
    }

    #[test]
    fn attachments_are_copied_as_a_description() {
        let file = json!({"filename":"图.png","media_type":"image/png","size":1536});
        let message = json!({"attachment":file,"caption":"初稿"});
        assert_eq!(copied_text(&message), "图片：图.png\n1.5 KiB\n初稿");
    }
}
