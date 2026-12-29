use super::*;
use chat_client::{MessageRevision, PageChanges};

fn merge_quote(quote: &mut Value, source: &Value) {
    if MessageRevision::of(source) > MessageRevision::of(quote) {
        quote["text"] = string(&source["text"])
            .chars()
            .take(160)
            .collect::<String>()
            .into();
        quote["deleted"] = source["deleted"].clone();
        quote["edited_at"] = source["edited_at"].clone();
    }
}

fn merge_reactions(row: &mut Value, other: &Value) {
    if row["deleted"] != true
        && number(&other["reaction_revision"]) > number(&row["reaction_revision"])
    {
        row["reaction_revision"] = other["reaction_revision"].clone();
        row["reactions"] = other["reactions"].clone();
    }
}

fn merge_message(row: &mut Value, other: &Value) {
    if row["deleted"] == true {
        return;
    }
    if other["deleted"] == true {
        row.clone_from(other);
        return;
    }
    if MessageRevision::of(other) > MessageRevision::of(row) {
        for key in ["text", "edited_at", "markdown", "mentions", "mention_all"] {
            row[key] = other[key].clone();
        }
    }
    merge_reactions(row, other);
    poll::merge_summary(row, &other["poll"]);
    if row["reply"]["id"].is_number() && row["reply"]["id"] == other["reply"]["id"] {
        merge_quote(&mut row["reply"], &other["reply"]);
    }
}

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
            merge_message(row, &self.messages[i]);
        }
        if let Some(update) = changes.get(id) {
            merge_message(row, update);
        }
        if let Some(update) = changes.reactions(id) {
            merge_reactions(row, update);
        }
        if let Some(summary) = changes.poll(id) {
            poll::merge_summary(row, summary);
        }
        if let Some(id) = row["reply"]["id"].as_i64() {
            if let Ok(i) = search(id) {
                merge_quote(&mut row["reply"], &self.messages[i]);
            }
            if let Some(source) = changes.get(id) {
                merge_quote(&mut row["reply"], source);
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
                merge_quote(&mut row["reply"], &message);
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
            merge_reactions(row, update);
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
            return self.measure(self.top, false);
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
        let target = restore.or_else(|| {
            self.anchor
                .or(self.first_unread)
                .map(|id| reading::Position { id, offset: 48. })
        });
        if let Some(pos) = target
            && self.messages.iter().any(|m| m["id"] == pos.id)
        {
            return self.measure(Some(pos), false);
        }
        self.latest()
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
