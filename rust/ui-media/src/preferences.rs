pub mod qt;

use directories::ProjectDirs;
use serde::{Serialize, de::DeserializeOwned};
use std::{fs, io, path::PathBuf};

fn directory() -> io::Result<PathBuf> {
    ProjectDirs::from("io.github", "gyl30", "chat-rust")
        .map(|app| app.config_dir().to_owned())
        .ok_or_else(|| io::Error::other("找不到配置目录"))
}

pub fn load<T: DeserializeOwned>(name: &str) -> io::Result<T> {
    Ok(serde_json::from_slice(&fs::read(directory()?.join(name))?)?)
}

pub fn save(name: &str, value: impl Serialize) -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let file = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(file.as_file(), &value)?;
    file.persist(dir.join(name))?;
    Ok(())
}

pub fn folder_file(server: &str, user: i64) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    server.trim().hash(&mut hash);
    format!("folders-{:016x}-{user}.json", hash.finish())
}

const LOGIN_HISTORY: &str = "recent_accounts.json";

#[derive(Default, serde::Deserialize, Serialize)]
struct LoginHistory {
    accounts: Vec<String>,
    server: Option<String>,
}

impl LoginHistory {
    fn remember(&mut self, username: &str, server: &str) {
        self.accounts.retain(|previous| previous != username);
        self.accounts.insert(0, username.to_owned());
        self.accounts.truncate(5);
        self.server = remembered_server(server);
    }
}

fn remembered_server(server: &str) -> Option<String> {
    let url = url::Url::parse(server).ok()?;
    (matches!(url.scheme(), "ws" | "wss")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.to_string())
}

pub fn remember_login(username: &str, server: &str) {
    if username.is_empty() {
        return;
    }
    let mut recent = login_history();
    recent.remember(username, server);
    let _ = save(LOGIN_HISTORY, recent);
}

fn login_history() -> LoginHistory {
    load(LOGIN_HISTORY).unwrap_or_else(|_| LoginHistory {
        accounts: qt::list("login/recent_accounts"),
        server: qt::text("login/last_server_url"),
    })
}

pub fn recent_accounts() -> Vec<String> {
    login_history().accounts.into_iter().take(5).collect()
}

pub fn default_server() -> String {
    login_history()
        .server
        .and_then(|server| remembered_server(&server))
        .unwrap_or_else(|| "ws://100.90.77.1:18080/ws".into())
}

pub fn publish_url(server: &str, channel: i64) -> Option<String> {
    let mut url = url::Url::parse(&remembered_server(server.trim())?).ok()?;
    let scheme = if url.scheme() == "wss" {
        "https"
    } else {
        "http"
    };
    url.set_scheme(scheme).ok()?;
    url.set_path(&format!("/api/v1/channels/{channel}/messages"));
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_recent_unique_and_exclude_endpoint_secrets() {
        let mut history = LoginHistory::default();
        for name in ["a", "b", "c", "d", "e", "f", "b"] {
            history.remember(name, "wss://example.test/ws");
        }
        assert_eq!(history.accounts, ["b", "f", "e", "d", "c"]);
        assert_eq!(history.server.as_deref(), Some("wss://example.test/ws"));
        for url in [
            "ws://user:secret@example.test/",
            "wss://example.test/ws?token=secret",
        ] {
            history.remember("b", url);
            assert!(history.server.is_none());
        }
    }

    #[test]
    fn publishing_uses_the_chat_origin_without_credentials() {
        assert_eq!(
            publish_url("wss://example.test/ws", 51).as_deref(),
            Some("https://example.test/api/v1/channels/51/messages")
        );
        assert_eq!(
            publish_url("ws://127.0.0.1:18080/ws", 17).as_deref(),
            Some("http://127.0.0.1:18080/api/v1/channels/17/messages")
        );
        assert!(publish_url("ws://example.test/ws?token=secret", 7).is_none());
    }
}
