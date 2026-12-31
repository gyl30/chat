use directories::ProjectDirs;
use serde::{Deserialize, Serialize, de::IntoDeserializer};
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Preference {
    #[default]
    System,
    Light,
    Dark,
    Xp,
    Platinum,
    Aqua,
}

impl Preference {
    fn path() -> io::Result<PathBuf> {
        let project = ProjectDirs::from("io.github", "gyl30", "chat-rust")
            .ok_or_else(|| io::Error::other("找不到应用目录"))?;
        Ok(project.config_dir().join("appearance.json"))
    }

    fn decode(bytes: &[u8]) -> serde_json::Result<Self> {
        let name: String = serde_json::from_slice(bytes)?;
        Self::deserialize(name.into_deserializer())
    }

    /// 没有保存过或无法读取时为 None。
    pub fn load() -> Option<Self> {
        Self::path()
            .and_then(fs::read)
            .ok()
            .and_then(|b| Self::decode(&b).ok())
    }

    pub fn save(self) -> io::Result<()> {
        let path = Self::path()?;
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("配置路径无效"))?;
        fs::create_dir_all(parent)?;
        let file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(file.as_file(), &self)?;
        file.persist(path)?;
        Ok(())
    }
}

impl Preference {
    pub const ALL: [Self; 6] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::Xp,
        Self::Platinum,
        Self::Aqua,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色 · Daylight",
            Self::Dark => "深色 · Midnight",
            Self::Xp => "经典 · XP",
            Self::Platinum => "经典 · Mac OS 9",
            Self::Aqua => "经典 · Mac OS X 10.6",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap()
    }

    pub fn resolve(self, dark: bool) -> Self {
        match self {
            Self::System if dark => Self::Dark,
            Self::System => Self::Light,
            other => other,
        }
    }
}

impl std::fmt::Display for Preference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_requires_a_json_string() {
        assert_eq!(
            Preference::decode(br#" "\u0078p" "#).unwrap(),
            Preference::Xp
        );
        for invalid in [r#"{"xp":null}"#, r#"["dark"]"#, "2", "null", r#""DARK""#] {
            assert!(Preference::decode(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }
}
