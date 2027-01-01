use crate::{
    download,
    install::{Install, State},
};
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    fs::File,
    path::Path,
    process::{Child, Command, ExitCode},
    thread,
    time::{Duration, Instant},
};

struct Running {
    child: Child,
    _lease: Option<File>,
}

impl Running {
    fn start(
        install: &Install,
        state: &State,
        version: u64,
        args: &[OsString],
        ready: Option<&Path>,
    ) -> Result<Self> {
        let path = install.executable(state, version)?;
        let lease = if version == state.base {
            None
        } else {
            let file = File::open(install.version_dir(version).join("running.lock"))?;
            file.lock_shared()?;
            Some(file)
        };
        let mut command = Command::new(path);
        command.args(args).env_remove("CHAT_UPDATE_READY");
        if let Some(marker) = ready {
            command.env("CHAT_UPDATE_READY", marker);
        }
        Ok(Self {
            child: command.spawn()?,
            _lease: lease,
        })
    }

    fn confirm(&mut self, marker: &Path) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut opened = None;
        loop {
            if let Some(exit) = self.child.try_wait()? {
                ensure!(exit.success() && marker.is_file(), "试运行提前退出 {exit}");
                return Ok(());
            }
            if marker.is_file()
                && opened.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(750)
            {
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "等待主窗口超时");
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn trial(install: &Install, state: &mut State, version: u64, args: &[OsString]) -> Result<Running> {
    // 先消费待试版本。断电后仍能启动旧版，且不会反复尝试同一版本。
    install.save(state)?;
    let dir = tempfile::tempdir_in(&install.dir)?;
    let marker = dir.path().join("ready");
    let mut running = Running::start(install, state, version, args, Some(&marker))?;
    if let Err(error) = running.confirm(&marker) {
        let _ = running.child.kill();
        let _ = running.child.wait();
        return Err(error);
    }
    state.previous = Some(state.active);
    state.active = version;
    if let Err(error) = install.save(state) {
        eprintln!("无法记录新版本，下次启动将重新读取本地状态 {error:#}");
    } else {
        install.prune();
    }
    Ok(running)
}

fn launch(install: &Install, args: &[OsString]) -> Result<Running> {
    let _lock = install.lock()?;
    let mut state = install.load()?;
    if let Some(version) = state.pending.take() {
        match trial(install, &mut state, version, args) {
            Ok(running) => return Ok(running),
            Err(error) => eprintln!(
                "版本 {version} 启动失败，恢复版本 {} {error:#}",
                state.active
            ),
        }
    }
    loop {
        match Running::start(install, &state, state.active, args, None) {
            Ok(running) => {
                install.prune();
                return Ok(running);
            }
            Err(error) if state.active != state.base => {
                eprintln!("版本 {} 无法启动，回退到旧版 {error:#}", state.active);
                state.active = state.previous.take().unwrap_or(state.base);
                if let Err(error) = install.save(&state) {
                    eprintln!("无法记录回退版本 {error:#}");
                }
            }
            Err(error) => return Err(error),
        }
    }
}

pub fn run(install: Install, args: Vec<OsString>) -> Result<ExitCode> {
    let mut running = launch(&install, &args)?;
    thread::spawn(move || {
        loop {
            if let Err(error) = download::stage(&install, None) {
                eprintln!("检查更新失败 {error:#}");
            }
            thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
    let status = running.child.wait()?;
    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}
