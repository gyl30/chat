use chat_client::{DownloadSource, Transfer};
use std::path::PathBuf;
use tempfile::TempPath;
use tokio::sync::{oneshot, watch};

pub(super) struct Worker {
    progress: watch::Receiver<Option<(u64, u64)>>,
    result: oneshot::Receiver<Result<TempPath, String>>,
}

impl Worker {
    pub fn start(
        transfer: Transfer,
        source: DownloadSource,
        path: PathBuf,
    ) -> Result<Self, String> {
        let (updates, progress) = watch::channel(None);
        let (mut done, result) = oneshot::channel();
        std::thread::Builder::new()
            .name("chat-download".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async {
                    let download =
                        transfer.stage_download(source, &path, u64::MAX, |bytes, total| {
                            updates.send_replace(Some((bytes, total)));
                        });
                    tokio::select! {
                        biased;
                        _ = done.closed() => {}
                        verified = download => {let _ = done.send(verified);}
                    }
                });
            })
            .map_err(|_| "无法启动下载")?;
        Ok(Self { progress, result })
    }

    pub fn poll(&mut self) -> Option<Result<TempPath, String>> {
        match self.result.try_recv() {
            Ok(verified) => Some(verified),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => Some(Err("下载中断".into())),
        }
    }

    pub fn progress(&mut self) -> Option<(u64, u64)> {
        *self.progress.borrow_and_update()
    }
}
