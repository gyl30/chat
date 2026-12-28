use super::*;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::{TcpListener, TcpStream},
    time::Instant,
};

/// 读完一个请求。每读一段请求体之前先等待，模拟缓慢但持续的上行。
pub(crate) async fn receive(listener: &TcpListener, pause: Duration) -> (TcpStream, Vec<u8>) {
    let mut stream = BufReader::new(listener.accept().await.unwrap().0);
    let mut length = 0;
    loop {
        let mut line = String::new();
        stream.read_line(&mut line).await.unwrap();
        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if line == "\r\n" {
            break;
        }
    }
    let mut body = vec![0; length];
    for part in body.chunks_mut((length / 8).max(1)) {
        tokio::time::sleep(pause).await;
        stream.read_exact(part).await.unwrap();
    }
    (stream.into_inner(), body)
}

pub(crate) async fn accept_part(listener: &TcpListener, pause: Duration) -> Vec<u8> {
    let (mut stream, body) = receive(listener, pause).await;
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nETag: \"part\"\r\nContent-Length: 0\r\n\r\n")
        .await
        .unwrap();
    body
}

pub(crate) fn transfer(commands: &mpsc::Sender<Command>, recordings: &Path) -> Transfer {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    Transfer::new(commands.downgrade(), recordings.into()).unwrap()
}

/// 代替会话答复附件请求，分片地址指向 listener。
async fn answer(mut commands: mpsc::Receiver<Command>, listener: &TcpListener, size: usize) {
    let url = format!("http://{}/part", listener.local_addr().unwrap());
    let mut id = json!(0);
    while let Some(command) = commands.recv().await {
        match command {
            Command::Upload(_, ack) => ack.send(Ok(())).unwrap(),
            Command::Request(method, params, reply) => {
                let done =
                    json!({"upload":id,"number":0,"size":size,"offset":size,"length":0,"url":""});
                let value = match method {
                    "begin_attachment" => {
                        id = params["client_id"].clone();
                        json!({"upload":id,"number":1,"size":size,"offset":0,"length":size,"url":url})
                    }
                    "confirm_attachment" => done,
                    "finish_attachment" => {
                        json!({"id":9,"client_id":id,"conversation":3,"attachment":{"size":size}})
                    }
                    "get_attachment" => json!({"url":url,"checksum":"","size":size}),
                    _ => json!({}),
                };
                let _ = reply.send(Ok(value));
            }
            _ => {}
        }
    }
}

async fn slow_upload(pause: Duration) -> Result<Value> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("慢.bin");
    let bytes = vec![7; 1024 * 1024];
    std::fs::write(&path, &bytes).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (tx, commands) = mpsc::channel(8);
    let transfer = transfer(&tx, dir.path());
    tokio::select! {
        result = transfer.upload(3, 0, &path) => result,
        _ = answer(commands, &listener, bytes.len()) => unreachable!(),
        _ = async {
            assert_eq!(accept_part(&listener, pause).await, bytes);
            std::future::pending::<()>().await
        } => unreachable!(),
    }
}

#[tokio::test(start_paused = true)]
async fn slow_upload_with_steady_progress_succeeds() {
    // 整个分片用时 800 秒，任一读取超时都早已到期。
    let receipt = slow_upload(Duration::from_secs(100)).await.unwrap();
    assert_eq!(receipt["id"], 9);
}

#[tokio::test(start_paused = true)]
async fn upload_ends_when_the_signed_url_expires() {
    let start = Instant::now();
    assert_eq!(
        slow_upload(Duration::from_secs(1000)).await.unwrap_err(),
        STOPPED
    );
    assert_eq!(start.elapsed().as_secs(), 900);
}

#[tokio::test(start_paused = true)]
async fn silent_download_still_ends_early() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (tx, commands) = mpsc::channel(8);
    let transfer = transfer(&tx, dir.path());
    let target = dir.path().join("无响应.bin");
    let start = Instant::now();
    let result = tokio::select! {
        result = transfer.download(3, 9, &target) => result,
        _ = answer(commands, &listener, 10) => unreachable!(),
        _ = async {
            let _stream = receive(&listener, Duration::ZERO).await;
            std::future::pending::<()>().await
        } => unreachable!(),
    };
    assert_eq!(result.unwrap_err(), STOPPED);
    assert_eq!(start.elapsed().as_secs(), 45);
}
