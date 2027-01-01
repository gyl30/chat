mod download;
mod install;
mod launch;
mod release;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use install::Install;
use release::Client;
use std::{ffi::OsString, path::PathBuf, process::ExitCode};

#[derive(Parser)]
#[command(about = "管理 Chat 桌面客户端的签名版本")]
struct Options {
    /// 客户端安装目录，默认为更新器所在目录
    #[arg(long)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 生成发布密钥，不覆盖已有文件
    Keygen {
        #[arg(long)]
        private: PathBuf,
        #[arg(long)]
        public: PathBuf,
    },
    /// 将一个客户端发布到服务端更新目录
    Publish {
        client: Client,
        #[arg(long)]
        version: u64,
        #[arg(long)]
        binary: PathBuf,
        #[arg(long)]
        themes: Option<PathBuf>,
        #[arg(long)]
        private: PathBuf,
        #[arg(long)]
        dir: PathBuf,
    },
    /// 为已安装的可信版本固定发布公钥和更新源
    Init {
        client: Client,
        #[arg(long)]
        server: String,
        #[arg(long)]
        public: PathBuf,
        #[arg(long)]
        version: u64,
    },
    /// 查看本机版本和待试运行版本
    Status { client: Client },
    /// 查询并验证服务器清单，不下载程序
    Check { client: Client },
    /// 下载并校验，留待下次启动
    Stage {
        client: Client,
        /// 从指定的发布目录读取包，仍从服务器取得并验证清单
        #[arg(long)]
        artifacts: Option<PathBuf>,
    },
    /// 启动客户端并在后台检查更新
    Run {
        client: Client,
        #[arg(last = true)]
        args: Vec<OsString>,
    },
    /// 取消待试运行版本，或退回上一可用版本
    Rollback { client: Client },
}

fn main() -> Result<ExitCode> {
    let options = Options::parse();
    let root = match options.root {
        Some(root) => root.canonicalize().context("找不到安装目录")?,
        None => std::env::current_exe()?
            .parent()
            .context("无法定位更新器")?
            .to_owned(),
    };
    let install = |client| Install::new(&root, client);
    match options.command {
        Command::Keygen { private, public } => release::keygen(&private, &public)?,
        Command::Publish {
            client,
            version,
            binary,
            themes,
            private,
            dir,
        } => {
            release::publish(client, version, &binary, themes.as_deref(), &private, &dir)?;
            println!("已发布 {} 版本 {version}", client.manifest());
        }
        Command::Init {
            client,
            server,
            public,
            version,
        } => {
            install(client).init(server, &public, version)?;
        }
        Command::Status { client } => install(client).status()?,
        Command::Check { client } => download::check(&install(client))?,
        Command::Stage { client, artifacts } => {
            download::stage(&install(client), artifacts.as_deref())?
        }
        Command::Run { client, args } => return launch::run(install(client), args),
        Command::Rollback { client } => install(client).rollback()?,
    }
    Ok(ExitCode::SUCCESS)
}
