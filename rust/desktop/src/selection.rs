use super::*;

impl Timeline {
    pub fn selected_text(&self) -> String {
        self.messages
            .iter()
            .filter(|m| self.selection.contains(&number(&m["id"])))
            .map(|m| string(&m["text"]))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn toggle(&mut self, mid: i64, extend: bool) -> Result<(), &'static str> {
        if mid == 0 {
            self.selection.clear();
            self.selection_base = 0;
        } else if extend && self.selection_base != 0 {
            let start = mid.min(self.selection_base);
            let end = mid.max(self.selection_base);
            let mut range = self.selection.clone();
            for m in &self.messages {
                let id = number(&m["id"]);
                if (start..=end).contains(&id) && m["content"] == "message" && m["deleted"] != true
                {
                    range.insert(id);
                }
            }
            if range.len() > 50 {
                return Err("最多合并 50 条消息");
            }
            self.selection = range;
        } else if !self.selection.remove(&mid) {
            if self.selection.len() >= 50 {
                return Err("最多合并 50 条消息");
            }
            self.selection.insert(mid);
            self.selection_base = mid;
        }
        self.selected = 0;
        Ok(())
    }
}

impl App {
    pub fn detail(&mut self) {
        let conversation = self.timeline.id;
        let message = self.timeline.selected;
        let selected = find(&self.timeline.messages, message);
        if selected["content"] == "bundle" {
            self.call(
                "get_forwarded_messages",
                json!({ "conversation":conversation, "message":message }),
            );
        } else if selected["content"] == "poll" {
            self.load_voters(json!({ "conversation":conversation, "message":message,"choice":1 }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_selection_is_ordered_and_skips_withdrawn_messages() {
        let mut t = Timeline {
            messages: (1..=6)
                .map(
                    |n| json!({"id":n,"content":"message","text":format!("行 {n}"),"deleted":n==4}),
                )
                .collect(),
            ..Default::default()
        };
        t.toggle(5, false).unwrap();
        t.toggle(2, true).unwrap();
        assert_eq!(t.selected_text(), "行 2\n行 3\n行 5");
        t.toggle(2, false).unwrap();
        assert_eq!(t.selected_text(), "行 3\n行 5");
    }
}
