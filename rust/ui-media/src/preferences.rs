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
    let mut recent: LoginHistory = load(LOGIN_HISTORY).unwrap_or_default();
    recent.remember(username, server);
    let _ = save(LOGIN_HISTORY, recent);
}

pub fn recent_accounts() -> Vec<String> {
    let recent: LoginHistory = load(LOGIN_HISTORY).unwrap_or_default();
    recent.accounts.into_iter().take(5).collect()
}

pub fn default_server() -> String {
    load::<LoginHistory>(LOGIN_HISTORY)
        .ok()
        .and_then(|recent| remembered_server(&recent.server?))
        .unwrap_or_else(|| "ws://100.90.77.1:18080/ws".into())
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
}
