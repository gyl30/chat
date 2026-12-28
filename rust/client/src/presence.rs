use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Presence(BTreeSet<i64>);

impl Presence {
    pub fn is_online(&self, user: i64) -> bool {
        self.0.contains(&user)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn replace(&mut self, snapshot: &Value) {
        self.clear();
        for row in snapshot["users"].as_array().into_iter().flatten() {
            self.update(row);
        }
    }

    pub fn update(&mut self, row: &Value) {
        let Some(user) = row["user"].as_i64().filter(|&id| id > 0) else {
            return;
        };
        match row["online"].as_bool() {
            Some(true) => {
                self.0.insert(user);
            }
            Some(false) => {
                self.0.remove(&user);
            }
            None => {}
        }
    }
}
