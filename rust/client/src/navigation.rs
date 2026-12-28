/// 按窗口呈现的顺序选择相邻会话。无当前项时从对应一端进入，到达边界后停留。
pub fn adjacent_conversation(
    ids: impl Iterator<Item = i64>,
    active: i64,
    previous: bool,
) -> Option<i64> {
    let mut ids = ids.peekable();
    let first = ids.peek().copied();
    let mut last = None;
    while let Some(id) = ids.next() {
        if id == active {
            return if previous { last } else { ids.next() };
        }
        last = Some(id);
    }
    if previous { last } else { first }
}

// İ 和 K 的小写映射包含 ASCII 字母，不能用原文中缺少 i 或 k 排除匹配。
fn ascii_probe(c: char) -> bool {
    c.is_ascii_lowercase() && !matches!(c, 'i' | 'k')
}

#[derive(Default)]
pub struct RoomFilter {
    query: String,
    literal: bool,
    probe: Option<char>,
}

impl RoomFilter {
    pub fn new(query: &str) -> Self {
        let query = query.trim().to_lowercase();
        Self {
            literal: chat_protocol::literal_query(&query),
            probe: query.chars().find(|&c| ascii_probe(c)),
            query,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.is_empty() {
            return true;
        }
        if self.literal {
            return fields.iter().any(|field| field.contains(&self.query));
        }
        fields.iter().any(|field| {
            if let Some(c) = self.probe
                && !field.contains(c)
                && !field.contains(c.to_ascii_uppercase())
            {
                return false;
            }
            field.to_lowercase().contains(&self.query)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_probe_cannot_reject_a_unicode_match() {
        for c in char::MIN..=char::MAX {
            for lower in c.to_lowercase().filter(|&ch| ascii_probe(ch)) {
                assert!(c.eq_ignore_ascii_case(&lower));
            }
        }
    }

    #[test]
    fn navigation_follows_visible_order_without_wrapping() {
        let pick =
            |active, previous| adjacent_conversation([9, 3, 12].into_iter(), active, previous);
        assert_eq!(pick(3, true), Some(9));
        assert_eq!(pick(3, false), Some(12));
        assert_eq!(pick(12, false), None);
        assert_eq!(pick(9, true), None);
        assert_eq!(pick(0, false), Some(9));
        assert_eq!(pick(7, true), Some(12));
        assert_eq!(adjacent_conversation(std::iter::empty(), 0, false), None);
    }
}
