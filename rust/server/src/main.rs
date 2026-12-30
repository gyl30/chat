mod account;
mod attachments;
mod avatar;
mod contacts;
mod conversations;
mod error;
mod messages;
mod publishing;
mod session;
mod storage;
mod transport;

use clap::Parser;
use error::{Error, RpcResult};
use session::{Context, State, View};
use std::{
    net::{IpAddr, Ipv4Addr},
    num::{NonZeroU16, NonZeroUsize},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use storage::Database;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Parser)]
struct Options {
    port: NonZeroU16,
    max_connections: NonZeroUsize,
    sqlite_file: PathBuf,
    #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::UNSPECIFIED))]
    bind: IpAddr,
    #[arg(long, requires = "tls_key")]
    tls_cert: Option<PathBuf>,
    #[arg(long, requires = "tls_cert")]
    tls_key: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().skip(1).eq(["--sqlite-version"]) {
        let db = rusqlite::Connection::open_in_memory()?;
        let source: String = db.query_row("SELECT sqlite_source_id()", [], |r| r.get(0))?;
        println!("{}\n{source}", rusqlite::version());
        return Ok(());
    }
    let options = Options::parse();
    tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "TLS provider already initialized")?;
    let db = Database::start(&options.sqlite_file)?;
    attachments::initialize(&db).await?;
    let result = transport::serve(options, db.clone()).await;
    if tokio::time::timeout(std::time::Duration::from_secs(5), attachments::recover(&db))
        .await
        .is_err()
    {
        eprintln!("Attachment cleanup will resume on the next start");
    }
    result
}
