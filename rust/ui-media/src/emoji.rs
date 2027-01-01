use crate::preferences;

pub const CATEGORIES: &[(&str, &str, &[&str])] = &[
    (
        "😀",
        "表情",
        &[
            "😀", "😄", "😁", "😆", "😅", "😂", "🤣", "😊", "🙂", "😉", "😍", "🥰", "😘", "😋",
            "😜", "🤪", "🤔", "🤗", "🤭", "😐", "🙄", "😏", "😴", "😮", "😳", "🥺", "😢", "😭",
            "😤", "😡", "😱", "😎", "🤓", "😇", "🥳", "😬", "😌", "🤤", "😵", "🤯", "🤒", "🤧",
        ],
    ),
    (
        "👍",
        "手势",
        &[
            "👍", "👎", "👌", "✌️", "🤞", "🤟", "🤘", "👈", "👉", "👆", "👇", "☝️", "👋", "🤚",
            "🖐️", "✋", "👏", "🙌", "🙏", "🤝", "💪", "✊", "👊", "🤛", "🤜", "🫶", "✍️", "💅",
            "🤙", "🫡",
        ],
    ),
    (
        "🐶",
        "动物",
        &[
            "🐶", "🐱", "🐭", "🐹", "🐰", "🦊", "🐻", "🐼", "🐨", "🐯", "🦁", "🐮", "🐷", "🐸",
            "🐵", "🐔", "🐧", "🐦", "🦆", "🦉", "🐺", "🐴", "🦄", "🐝", "🦋", "🐢", "🐙", "🐬",
            "🐳", "🐟",
        ],
    ),
    (
        "🍎",
        "食物",
        &[
            "🍎", "🍊", "🍋", "🍌", "🍉", "🍇", "🍓", "🍒", "🍑", "🥭", "🍍", "🥑", "🍅", "🥕",
            "🌽", "🍞", "🧀", "🍔", "🍟", "🍕", "🌭", "🍜", "🍣", "🍰", "🍩", "🍪", "🍫", "🍦",
            "☕", "🍵", "🍺", "🍻", "🥂", "🍷",
        ],
    ),
    (
        "⚽",
        "活动",
        &[
            "⚽", "🏀", "🏈", "⚾", "🎾", "🏐", "🎱", "🏓", "🏸", "🥊", "🎯", "🎮", "🎲", "🎵",
            "🎤", "🎧", "🎸", "🎹", "🎬", "🎨", "🏆", "🥇", "🎉", "🎊", "🎁", "🎂", "🚗", "✈️",
            "🚀", "⛵",
        ],
    ),
    (
        "💡",
        "符号",
        &[
            "❤️", "🧡", "💛", "💚", "💙", "💜", "🖤", "💔", "💕", "💖", "✨", "⭐", "🌟", "🔥",
            "💥", "💯", "✅", "❌", "❓", "❗", "⚠️", "💡", "📌", "📎", "🔔", "🔒", "🔑", "💻",
            "📱", "📷",
        ],
    ),
];

const RECENT: &str = "recent_emoji.json";
const LIMIT: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Recent,
    Category(&'static [&'static str]),
}

#[derive(Default)]
pub struct Recent(Vec<&'static str>);

impl Recent {
    pub fn load() -> Self {
        let mut recent = Self::default();
        let items = match preferences::load::<Vec<String>>(RECENT) {
            Ok(items) => items,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                preferences::qt::list("emoji/recent")
            }
            Err(_) => return recent,
        };
        for item in items.into_iter().take(LIMIT).rev() {
            if let Some(value) = CATEGORIES
                .iter()
                .flat_map(|(_, _, list)| list.iter().copied())
                .find(|e| *e == item)
            {
                recent.remember(value);
            }
        }
        recent
    }

    pub fn remember(&mut self, value: &'static str) {
        self.0.retain(|&e| e != value);
        self.0.insert(0, value);
        self.0.truncate(LIMIT);
    }

    pub fn items(&self) -> &[&'static str] {
        &self.0
    }

    pub fn save(&self) -> std::io::Result<()> {
        preferences::save(RECENT, &self.0)
    }

    pub fn first_tab(&self) -> Tab {
        if self.0.is_empty() {
            Tab::Category(CATEGORIES[0].2)
        } else {
            Tab::Recent
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_emoji_are_unique_and_most_recent_first() {
        let mut recent = Recent::default();
        assert!(matches!(recent.first_tab(), Tab::Category(_)));
        for &item in &CATEGORIES[0].2[..17] {
            recent.remember(item);
        }
        recent.remember("😂");
        assert_eq!(recent.first_tab(), Tab::Recent);
        assert_eq!(recent.0.len(), 16);
        assert_eq!(recent.0[0], "😂");
        assert_eq!(recent.0.iter().filter(|&&v| v == "😂").count(), 1);
        assert!(!recent.0.contains(&"😀"));
    }
}
