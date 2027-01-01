use anyhow::{Context, Result, anyhow, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use ring::{
    rand::SystemRandom,
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env::consts::{ARCH, OS},
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

pub const MAX_MANIFEST: usize = 64 * 1024;
const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_TOTAL: u64 = 192 * 1024 * 1024;
const QT_THEMES: &[&str] = &[
    "themes/aqua.json",
    "themes/aqua.qss",
    "themes/common.qss",
    "themes/daylight.json",
    "themes/daylight.qss",
    "themes/metrics.json",
    "themes/midnight.json",
    "themes/midnight.qss",
    "themes/platinum.json",
    "themes/platinum.qss",
    "themes/xp.json",
    "themes/xp.qss",
];

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    #[value(alias = "cpp")]
    Qt,
    #[value(alias = "rust")]
    Iced,
}

impl Client {
    pub fn binary(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Qt, false) => "chat-qt",
            (Self::Qt, true) => "client.exe",
            (Self::Iced, false) => "chat-desktop",
            (Self::Iced, true) => "chat-desktop.exe",
        }
    }

    pub fn manifest(self) -> String {
        let name = match self {
            Self::Qt => "qt",
            Self::Iced => "iced",
        };
        format!("{name}-{OS}-{ARCH}.json")
    }

    fn themes(self) -> &'static [&'static str] {
        match self {
            Self::Qt => QT_THEMES,
            Self::Iced => &[],
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    schema: u32,
    client: Client,
    target: String,
    pub version: u64,
    pub files: Vec<Artifact>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Release {
    fn validate(&self, client: Client) -> Result<()> {
        ensure!(self.schema == 1 && self.version > 0, "版本格式无效");
        ensure!(
            self.client == client && self.target == format!("{OS}-{ARCH}"),
            "客户端或平台不匹配"
        );
        let expected = std::iter::once(client.binary()).chain(client.themes().iter().copied());
        ensure!(
            self.files.len() == 1 + client.themes().len(),
            "发布文件数量错误"
        );
        let mut total = 0;
        for (file, path) in self.files.iter().zip(expected) {
            ensure!(file.path == path, "发布路径或顺序无效，应为 {path}");
            ensure!(file.size <= MAX_FILE, "{path} 过大");
            if file.size == 0 {
                ensure!(
                    path.ends_with(".qss") && file.sha256 == hex::encode(Sha256::digest([])),
                    "{path} 为空或校验值无效"
                );
            }
            ensure!(
                file.sha256.len() == 64
                    && file
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
                "{path} 的 SHA-256 格式无效"
            );
            total += file.size;
        }
        ensure!(total <= MAX_TOTAL, "发布内容过大");
        Ok(())
    }
}

pub fn verify(bytes: &[u8], public: &[u8], client: Client) -> Result<Release> {
    ensure!(bytes.len() <= MAX_MANIFEST, "发布清单过大");
    let envelope: Envelope = serde_json::from_slice(bytes)?;
    let payload = BASE64_STANDARD.decode(envelope.payload)?;
    let signature = BASE64_STANDARD.decode(envelope.signature)?;
    UnparsedPublicKey::new(&ED25519, public)
        .verify(&payload, &signature)
        .map_err(|_| anyhow!("发布签名无效"))?;
    let release: Release = serde_json::from_slice(&payload)?;
    release.validate(client)?;
    Ok(release)
}

fn sign(release: &Release, key: &Ed25519KeyPair) -> Result<Vec<u8>> {
    let payload = serde_json::to_vec(release)?;
    let envelope = Envelope {
        signature: BASE64_STANDARD.encode(key.sign(&payload)),
        payload: BASE64_STANDARD.encode(payload),
    };
    Ok(serde_json::to_vec(&envelope)?)
}

fn stage(dir: &Path, data: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    Ok(file)
}

pub fn keygen(private: &Path, public: &Path) -> Result<()> {
    ensure!(
        private != public && !private.try_exists()? && !public.try_exists()?,
        "密钥输出路径必须不同且不存在"
    );
    let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| anyhow!("无法生成签名密钥"))?;
    let key = Ed25519KeyPair::from_pkcs8(bytes.as_ref()).map_err(|_| anyhow!("签名密钥无效"))?;
    let secret = stage(private.parent().context("私钥路径无效")?, bytes.as_ref())?;
    let pin = stage(
        public.parent().context("公钥路径无效")?,
        key.public_key().as_ref(),
    )?;
    secret.persist_noclobber(private)?;
    pin.persist_noclobber(public)?;
    Ok(())
}

fn publish_file(dir: &Path, name: &str, data: &[u8]) -> Result<()> {
    let file = stage(dir, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
    }
    file.persist(dir.join(name))?;
    Ok(())
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let meta = path
        .symlink_metadata()
        .with_context(|| path.display().to_string())?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "{} 并非常规文件或过大",
        path.display()
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "{} 过大", path.display());
    Ok(bytes)
}

pub fn publish(
    client: Client,
    version: u64,
    binary: &Path,
    themes: Option<&Path>,
    private: &Path,
    dir: &Path,
) -> Result<()> {
    ensure!(version > 0, "版本号必须为正数");
    ensure!(
        themes.is_some() == (client == Client::Qt),
        "仅 Qt 发布须指定主题目录"
    );
    fs::create_dir_all(dir)?;
    ensure!(
        !private.canonicalize()?.starts_with(dir.canonicalize()?),
        "私钥不能放在发布目录中"
    );
    let secret = read_bounded(private, 4096)?;
    let key = Ed25519KeyPair::from_pkcs8(&secret).map_err(|_| anyhow!("签名密钥无效"))?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".publish.lock"))?;
    lock.try_lock().context("发布目录正被占用")?;
    let name = client.manifest();
    let current = dir.join(&name);
    if current.try_exists()? {
        let bytes = read_bounded(&current, MAX_MANIFEST as u64)?;
        let old = verify(&bytes, key.public_key().as_ref(), client)?;
        ensure!(version > old.version, "版本号必须大于 {}", old.version);
    }
    let mut release = Release {
        schema: 1,
        client,
        target: format!("{OS}-{ARCH}"),
        version,
        files: Vec::new(),
    };
    let mut remaining = MAX_TOTAL;
    let mut add = |path: &str, source: &Path| -> Result<()> {
        let bytes = read_bounded(source, remaining.min(MAX_FILE))?;
        ensure!(bytes != secret, "发布文件不能包含签名私钥");
        let size = bytes.len() as u64;
        let sha256 = hex::encode(Sha256::digest(&bytes));
        if size > 0 {
            publish_file(dir, &format!("{sha256}.bin"), &bytes)?;
        }
        remaining -= size;
        release.files.push(Artifact {
            path: path.to_owned(),
            size,
            sha256,
        });
        Ok(())
    };
    add(client.binary(), binary)?;
    if let Some(themes) = themes {
        for path in client.themes() {
            add(path, &themes.join(path.trim_start_matches("themes/")))?;
        }
    }
    release.validate(client)?;
    let envelope = sign(&release, &key)?;
    ensure!(envelope.len() <= MAX_MANIFEST, "发布清单过大");
    publish_file(dir, &name, &envelope)?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_release_contains_only_the_binary_and_shipped_themes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let secret = root.join("private");
        let pin = root.join("public");
        keygen(&secret, &pin)?;
        let public = fs::read(&pin)?;
        assert_eq!(public.len(), 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(secret.metadata()?.permissions().mode() & 0o777, 0o600);
        }
        assert!(keygen(&secret, &root.join("other")).is_err());
        assert!(keygen(&root.join("other"), &pin).is_err());
        assert!(!root.join("other").exists());
        let dir = root.join("dist");
        let binary = root.join("binary");
        let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../qt/themes");
        fs::write(&binary, b"Qt")?;
        publish(Client::Qt, 1, &binary, Some(&themes), &secret, &dir)?;
        let raw = fs::read(dir.join(Client::Qt.manifest()))?;
        let release = verify(&raw, &public, Client::Qt)?;
        assert_eq!(release.files.len(), 1 + themes.read_dir()?.count());
        for file in release.files {
            let blob = dir.join(format!("{}.bin", file.sha256));
            let bytes = if file.size == 0 {
                assert!(!blob.exists());
                Vec::new()
            } else {
                fs::read(blob)?
            };
            assert_eq!(file.size, bytes.len() as u64);
            assert_eq!(file.sha256, hex::encode(Sha256::digest(bytes)));
        }
        assert!(verify(&raw, &public, Client::Iced).is_err());
        assert!(verify(&raw, &[0; 32], Client::Qt).is_err());
        let mut tampered: Envelope = serde_json::from_slice(&raw)?;
        tampered.payload = BASE64_STANDARD.encode(b"{}");
        let error = verify(&serde_json::to_vec(&tampered)?, &public, Client::Qt).unwrap_err();
        assert_eq!(error.to_string(), "发布签名无效");
        Ok(())
    }

    #[test]
    fn failed_publish_preserves_the_last_signed_manifest() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let secret = root.join("private");
        keygen(&secret, &root.join("public"))?;
        let binary = root.join("binary");
        fs::write(&binary, b"Iced")?;
        let dir = root.join("dist");
        let manifest = dir.join(Client::Iced.manifest());
        let send = |v, path: &Path, out: &Path| publish(Client::Iced, v, path, None, &secret, out);
        assert!(send(1, &binary, root).is_err());
        assert!(send(1, &secret, &dir).is_err());
        send(2, &binary, &dir)?;
        let old = fs::read(&manifest)?;
        assert!(send(1, &binary, &dir).is_err());
        assert!(send(2, &binary, &dir).is_err());
        fs::write(&binary, [])?;
        assert!(send(3, &binary, &dir).is_err());
        assert_eq!(fs::read(&manifest)?, old);
        fs::write(&binary, b"Iced v3")?;
        send(3, &binary, &dir)?;
        let release = verify(
            &fs::read(manifest)?,
            &fs::read(root.join("public"))?,
            Client::Iced,
        )?;
        assert_eq!(release.version, 3);
        Ok(())
    }

    #[test]
    fn signature_does_not_override_destination_or_size_limits() -> Result<()> {
        let key = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
        let mut release = Release {
            schema: 1,
            version: 1,
            client: Client::Iced,
            target: format!("{OS}-{ARCH}"),
            files: vec![Artifact {
                path: Client::Iced.binary().to_owned(),
                size: 1,
                sha256: hex::encode(Sha256::digest(b"a")),
            }],
        };
        let check = |release: &Release| {
            verify(
                &sign(release, &key)?,
                key.public_key().as_ref(),
                Client::Iced,
            )
        };
        check(&release)?;
        release.files[0].size = MAX_FILE + 1;
        assert!(check(&release).is_err());
        release.files[0].size = 1;
        release.files[0].path = "../other".into();
        assert!(check(&release).is_err());
        release.files[0].path = Client::Iced.binary().to_owned();
        release.target = "other-platform".into();
        assert!(check(&release).is_err());
        Ok(())
    }
}
