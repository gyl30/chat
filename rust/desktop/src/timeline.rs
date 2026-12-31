use super::*;
use chat_client::{PageChanges, merge};
use reading::Aim;

impl Timeline {
    pub fn parse(&mut self, message: &Value) {
        let id = number(&message["id"]);
        if self.menu == Menu::Excerpt && self.selected == id {
            self.menu = Menu::Closed;
            self.excerpt = Default::default();
        }
        if message["markdown"] == true && message["deleted"] != true {
            let body = string(&message["text"]);
            let parsed = iced::widget::markdown::parse(body).collect::<Vec<_>>();
            if !parsed.is_empty() {
                self.markdown.insert(id, parsed);
                return;
            }
        }
        self.markdown.remove(&id);
    }

    pub fn reconcile(&self, row: &mut Value, changes: &PageChanges) -> Result<usize, usize> {
        let search = |id| {
            self.messages
                .binary_search_by_key(&id, |m| number(&m["id"]))
        };
        let id = number(&row["id"]);
        let index = search(id);
        if let Ok(i) = index {
            merge::message(row, &self.messages[i]);
        }
        if let Some(update) = changes.get(id) {
            merge::message(row, update);
        }
        if let Some(update) = changes.reactions(id) {
            merge::reactions(row, update);
        }
        if let Some(summary) = changes.poll(id) {
            merge::summary(row, summary);
        }
        if let Some(id) = row["reply"]["id"].as_i64() {
            if let Ok(i) = search(id) {
                merge::quote(&mut row["reply"], &self.messages[i]);
            }
            if let Some(source) = changes.get(id) {
                merge::quote(&mut row["reply"], source);
            }
        }
        index
    }

    pub fn update_message(&mut self, mut message: Value, changes: &mut PageChanges) {
        let Some(id) = message["id"].as_i64() else {
            return;
        };
        let index = self.reconcile(&mut message, changes);
        changes.record(&message);
        for row in &mut self.messages {
            if row["reply"]["id"] == id {
                merge::quote(&mut row["reply"], &message);
            }
        }
        if let Ok(index) = index {
            self.parse(&message);
            self.messages[index] = message;
        }
    }

    pub fn update_reactions(&mut self, update: &Value, changes: &mut PageChanges) {
        let id = number(&update["message"]);
        changes.record_reactions(id, update);
        if let Some(row) = self.messages.iter_mut().find(|m| m["id"] == id) {
            merge::reactions(row, update);
        }
    }

    pub fn replace_page(
        &mut self,
        params: &Value,
        result: &Value,
        user: i64,
        changes: &PageChanges,
    ) -> Task<Action> {
        self.loading = false;
        self.status.clear();
        let opening = std::mem::take(&mut self.opening);
        let older = params["before"].is_number();
        let newer = params["after"].is_number();
        let mut page = items(&result["messages"]).to_vec();
        for row in &mut page {
            let _ = self.reconcile(row, changes);
        }
        if !newer {
            self.has_more = result["has_more"] == true
        }
        if !older {
            self.has_newer = result["has_newer"] == true
        }
        self.last_read = items(&result["read_positions"])
            .iter()
            .find(|x| x["user"] == user)
            .map(|x| number(&x["message"]))
            .unwrap_or_default();
        self.receipts.merge_history(result, user);
        if older || newer {
            page.append(&mut self.messages);
            page.sort_by_key(|v| number(&v["id"]));
            page.dedup_by_key(|v| number(&v["id"]));
        } else {
            self.anchor = params["around"].as_i64();
            self.first_unread = result["first_unread"].as_i64();
            self.scrolled_up = self.anchor.is_some() || self.has_newer;
            self.selection.clear();
        }
        self.markdown.clear();
        for m in &page {
            self.parse(m)
        }
        self.messages = page;
        if older || newer {
            if !self.scrolled_up {
                return self.latest();
            }
            return self.measure(self.top.map(Aim::At), false);
        }
        let mut restore = self.restore.take();
        if restore.is_some() {
            self.anchor = None;
            // 等待期间读者可能已经在先显示的内容里滚动。
            if opening
                && let Some(top) = self.top
                && self.messages.iter().any(|m| m["id"] == top.id)
            {
                restore = Some(top);
            }
        }
        let loaded = |id: i64| self.messages.iter().any(|m| m["id"] == id);
        if let Some(pos) = restore.filter(|pos| loaded(pos.id)) {
            return self.measure(Some(Aim::At(pos)), false);
        }
        if let Some(id) = self.anchor.filter(|&id| loaded(id)) {
            return self.jump(id);
        }
        match self.first_unread.filter(|&id| loaded(id)) {
            Some(id) => self.measure(Some(Aim::Unread(id)), false),
            None => self.latest(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_messages_keep_newer_page_and_anchor() {
        let mut t = Timeline::default();
        let changes = PageChanges::default();
        let _ = t.replace_page(
            &json!({"around":3}),
            &json!({"messages":[{"id":2},{"id":3}],"has_newer":true,"has_more":true}),
            1,
            &changes,
        );
        let _ = t.replace_page(
            &json!({"before":2}),
            &json!({"messages":[{"id":1},{"id":2}]}),
            1,
            &changes,
        );
        assert_eq!(t.anchor, Some(3));
        assert!(t.has_newer);
        assert_eq!(
            t.messages
                .iter()
                .map(|m| number(&m["id"]))
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }
}
