//! 首次启动时沿用 Qt 客户端的设置，只读取，不改动它的文件。
use std::{collections::HashMap, path::PathBuf, sync::LazyLock};

type Values = HashMap<String, Vec<String>>;

static SETTINGS: LazyLock<Values> = LazyLock::new(|| {
    file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
});

#[cfg(target_os = "linux")]
fn file() -> Option<PathBuf> {
    let home = directories::BaseDirs::new()?;
    Some(home.config_dir().join("chat/chat_qt.conf"))
}

/// Windows 和 macOS 上 Qt 不使用 INI 文件。
#[cfg(not(target_os = "linux"))]
fn file() -> Option<PathBuf> {
    None
}

pub fn text(key: &str) -> Option<String> {
    SETTINGS.get(key)?.first().cloned()
}

pub fn flag(key: &str) -> Option<bool> {
    text(key)?.parse().ok()
}

pub fn list(key: &str) -> Vec<String> {
    let mut values = SETTINGS.get(key).cloned().unwrap_or_default();
    values.retain(|value| !value.is_empty() && value != "@Invalid()");
    values
}

fn parse(text: &str) -> Values {
    let mut section = String::new();
    let mut values = Values::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.to_owned();
        } else if let Some((key, value)) = line.split_once('=') {
            values.insert(format!("{section}/{key}"), split(value));
        }
    }
    values
}

/// 按逗号拆开并还原引号和转义，规则与 QSettings 的 INI 格式一致。
fn split(value: &str) -> Vec<String> {
    let mut items = vec![String::new()];
    let mut quoted = false;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        let item = items.last_mut().unwrap();
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => items.push(String::new()),
            ' ' if !quoted && item.is_empty() => {}
            '\\' => match chars.next() {
                Some('x') => {
                    let mut code = 0;
                    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) {
                        code = code * 16 + digit;
                        chars.next();
                        if code > 0xfff {
                            break;
                        }
                    }
                    item.extend(char::from_u32(code));
                }
                Some('n') => item.push('\n'),
                Some(other) => item.push(other),
                None => {}
            },
            _ => item.push(c),
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_values_are_read_with_lists_quotes_and_escapes() {
        let values = parse(
            "[appearance]\nmode=midnight\nchat_background=2\n\n[login]\n\
             last_server_url=ws://example.test/ws\n\
             recent_accounts=me, 小林, \"a, b\", \\x5c0f\\x6797\n",
        );
        assert_eq!(values["appearance/mode"], ["midnight"]);
        assert_eq!(values["login/last_server_url"], ["ws://example.test/ws"]);
        assert_eq!(
            values["login/recent_accounts"],
            ["me", "小林", "a, b", "小林"]
        );
    }
}
