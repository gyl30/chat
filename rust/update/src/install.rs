use crate::release::{self, Client};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub server: String,
    pub public_key: [u8; 32],
    pub base: u64,
    pub active: u64,
    pub previous: Option<u64>,
    pub pending: Option<u64>,
    pub highest: u64,
}

pub struct Install {
    root: PathBuf,
    pub dir: PathBuf,
    pub client: Client,
}

impl Install {
    pub fn new(root: &Path, client: Client) -> Self {
        Self {
            dir: root.join(".updates").join(client.binary()),
            root: root.to_owned(),
            client,
        }
    }

    pub fn init(&self, server: String, public: &Path, version: u64) -> Result<()> {
        crate::download::endpoint(&server)?;
        let public_key = fs::read(public)?
            .try_into()
            .ok()
            .context("公钥必须为 32 字节")?;
        ensure!(
            self.root.join(self.client.binary()).is_file(),
            "未找到已安装的客户端"
        );
        fs::create_dir_all(&self.dir)?;
        let _lock = self.lock()?;
        if self.dir.join("state.json").try_exists()? {
            let state = self.load()?;
            ensure!(
                state.server == server && state.public_key == public_key && state.base == version,
                "已有更新配置，拒绝重置公钥、来源或初始版本"
            );
            return Ok(());
        }
        self.save(&State {
            server,
            public_key,
            base: version,
            active: version,
            previous: None,
            pending: None,
            highest: version,
        })
    }

    pub fn lock(&self) -> Result<File> {
        let file = self.lock_file("state.lock")?;
        file.lock()?;
        Ok(file)
    }

    pub fn lock_file(&self, name: &str) -> Result<File> {
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(name))
            .context("无法打开更新锁，请先执行 init")
    }

    pub fn load(&self) -> Result<State> {
        let bytes =
            fs::read(self.dir.join("state.json")).context("无法读取更新状态，请先执行 init")?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn save(&self, state: &State) -> Result<()> {
        let mut file = NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer(&mut file, state)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(self.dir.join("state.json"))?;
        sync_dir(&self.dir)
    }

    pub fn version_dir(&self, version: u64) -> PathBuf {
        self.dir.join(format!("v{version}"))
    }

    pub fn executable(&self, state: &State, version: u64) -> Result<PathBuf> {
        if version == state.base {
            return Ok(self.root.join(self.client.binary()));
        }
        let dir = self.version_dir(version);
        let bytes = fs::read(dir.join("release.json"))?;
        let signed = release::verify(&bytes, &state.public_key, self.client)?;
        ensure!(signed.version == version, "本地版本与清单不符");
        for entry in signed.files {
            verify_file(&dir.join(&entry.path), &entry)?;
        }
        Ok(dir.join(self.client.binary()))
    }

    pub fn status(&self) -> Result<()> {
        let s = self.load()?;
        println!(
            "{}",
            serde_json::json!({
                "client": self.client, "active": s.active, "previous": s.previous,
                "pending": s.pending, "highest": s.highest, "base": s.base, "server": s.server
            })
        );
        Ok(())
    }

    pub fn rollback(&self) -> Result<()> {
        let _lock = self.lock()?;
        let mut s = self.load()?;
        if s.pending.take().is_none() {
            let previous = s.previous.take().context("没有待取消或可回退的版本")?;
            self.executable(&s, previous)?;
            s.active = previous;
        }
        self.save(&s)?;
        self.prune();
        self.status()
    }

    pub fn prune(&self) {
        if let Err(error) = self.remove_obsolete() {
            eprintln!("清理旧版本失败 {error:#}");
        }
    }

    fn remove_obsolete(&self) -> Result<()> {
        let state = self.load()?;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(n) = name
                .to_str()
                .and_then(|s| s.strip_prefix('v')?.parse::<u64>().ok())
            else {
                continue;
            };
            if n == state.active
                || Some(n) == state.previous
                || Some(n) == state.pending
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let path = entry.path();
            if path == self.version_dir(n)
                && let Ok(lease) = File::open(path.join("running.lock"))
                && lease.try_lock().is_ok()
            {
                drop(lease);
                fs::remove_dir_all(path)?;
            }
        }
        Ok(())
    }
}

pub fn verify_file(path: &Path, entry: &release::Artifact) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() == entry.size,
        "文件大小与清单不符 {}",
        entry.path
    );
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    ensure!(
        hex::encode(hash.finalize()) == entry.sha256,
        "文件校验失败 {}",
        entry.path
    );
    Ok(())
}

pub fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
