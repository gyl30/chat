use crate::{
    install::{Install, State, sync_dir, verify_file},
    release::{self, MAX_MANIFEST, Release},
};
use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, blocking::Client, redirect::Policy};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read, Write},
    path::Path,
    time::Duration,
};
use url::{Host, Url};

pub fn endpoint(server: &str) -> Result<Url> {
    let url = Url::parse(server)?;
    let allowed = match url.host() {
        Some(Host::Ipv4(ip)) => {
            ip.is_loopback() || ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1])
        }
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        _ => false,
    };
    ensure!(
        allowed
            && matches!(url.scheme(), "http" | "https")
            && url.path() == "/"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "更新地址必须是 Tailscale 或回环 IP 的 HTTP(S) 服务根地址"
    );
    Ok(url.join("/api/v1/updates/")?)
}

struct Source {
    http: Client,
    base: Url,
}

impl Source {
    fn new(server: &str) -> Result<Self> {
        let base = endpoint(server)?;
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(180))
            .build()?;
        Ok(Self { http, base })
    }

    fn manifest(&self, install: &Install, state: &State) -> Result<(Release, Vec<u8>)> {
        let url = self.base.join(&install.client.manifest())?;
        let response = self.http.get(url).timeout(Duration::from_secs(12)).send()?;
        ensure!(
            response.status() == StatusCode::OK,
            "清单请求失败 {}",
            response.status()
        );
        let mut bytes = Vec::new();
        response
            .take(MAX_MANIFEST as u64 + 1)
            .read_to_end(&mut bytes)?;
        let release = release::verify(&bytes, &state.public_key, install.client)?;
        Ok((release, bytes))
    }

    fn fetch(
        &self,
        dir: &Path,
        entry: &release::Artifact,
        executable: bool,
        artifacts: Option<&Path>,
    ) -> Result<()> {
        let path = dir.join(&entry.path);
        let mut output = File::create_new(&path)?;
        let name = format!("{}.bin", entry.sha256);
        if let Some(root) = artifacts.filter(|_| entry.size > 0) {
            let file = root.join(name);
            ensure!(file.symlink_metadata()?.is_file(), "发布包必须是普通文件");
            io::copy(&mut File::open(file)?.take(entry.size + 1), &mut output)?;
        } else if entry.size > 0 {
            let url = self.base.join(&name)?;
            let seconds = (30 + entry.size.div_ceil(64 * 1024)).clamp(180, 1800);
            let response = self
                .http
                .get(url)
                .timeout(Duration::from_secs(seconds))
                .send()?;
            ensure!(
                response.status() == StatusCode::OK,
                "下载失败 {}",
                response.status()
            );
            ensure!(
                response
                    .content_length()
                    .is_none_or(|len| len == entry.size),
                "文件长度不符"
            );
            io::copy(&mut response.take(entry.size + 1), &mut output)?;
        }
        verify_file(&path, entry)?;
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            output.set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(not(unix))]
        let _ = executable;
        output.sync_all()?;
        Ok(())
    }
}

pub fn check(install: &Install) -> Result<()> {
    let state = install.load()?;
    let (release, _) = Source::new(&state.server)?.manifest(install, &state)?;
    println!(
        "当前版本 {}，发布版本 {}，可更新 {}",
        state.active,
        release.version,
        release.version > state.highest
    );
    Ok(())
}

pub fn stage(install: &Install, artifacts: Option<&Path>) -> Result<()> {
    let lock = install.lock_file("download.lock")?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            println!("另一进程正在检查更新");
            return Ok(());
        }
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    let incoming = install.dir.join("incoming");
    if incoming.try_exists()? {
        fs::remove_dir_all(&incoming)?;
    }
    let state = install.load()?;
    let source = Source::new(&state.server)?;
    let (release, bytes) = source.manifest(install, &state)?;
    let version = release.version;
    if version <= state.highest {
        return Ok(());
    }

    fs::create_dir(&incoming)?;
    let result = (|| {
        if install.client == release::Client::Qt {
            fs::create_dir(incoming.join("themes"))?;
        }
        for entry in &release.files {
            source
                .fetch(
                    &incoming,
                    entry,
                    entry.path == install.client.binary(),
                    artifacts,
                )
                .with_context(|| format!("下载 {} 失败", entry.path))?;
        }
        if install.client == release::Client::Qt {
            sync_dir(&incoming.join("themes"))?;
        }
        File::create_new(incoming.join("running.lock"))?;
        let mut manifest = File::create_new(incoming.join("release.json"))?;
        manifest.write_all(&bytes)?;
        manifest.sync_all()?;
        drop(manifest);
        sync_dir(&incoming)?;

        let _lock = install.lock()?;
        let mut current = install.load()?;
        ensure!(
            state.server == current.server && state.public_key == current.public_key,
            "更新来源已改变"
        );
        ensure!(version > current.highest, "版本已处理");
        if install.version_dir(version).try_exists()? {
            install.prune();
        }
        fs::rename(&incoming, install.version_dir(version))?;
        sync_dir(&install.dir)?;
        current.highest = version;
        current.pending = Some(version);
        install.save(&current)?;
        install.prune();
        println!("版本 {version} 已验证，下次启动时试运行");
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(incoming);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::endpoint;

    #[test]
    fn feed_stays_on_the_configured_tailnet_or_loopback_ip() {
        for value in [
            "http://100.90.77.1:18080",
            "https://100.64.0.0",
            "https://100.127.255.255",
            "http://[fd7a:115c:a1e0::1]",
            "http://127.0.0.1:3123",
        ] {
            assert!(endpoint(value).is_ok(), "{value}");
        }
        for value in [
            "http://100.63.255.255",
            "http://100.128.0.0",
            "http://example.com",
            "http://user@127.0.0.1",
            "http://127.0.0.1/?a",
            "http://127.0.0.1/ws",
            "file:///tmp/updates",
        ] {
            assert!(endpoint(value).is_err(), "{value}");
        }
    }
}
