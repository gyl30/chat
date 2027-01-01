mod updates;

use crate::{
    Database, Error, Options, RpcResult,
    account::{self, Client},
    attachments, now,
    session::{self, Handler},
};
use axum::{
    Router,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::{StatusCode, header},
    routing::get,
};
use chat_protocol::{MAX_REQUEST_SIZE, Request};
use futures_util::{StreamExt, stream::FuturesUnordered};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, mpsc, watch},
    time::{Instant, sleep_until, timeout},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

const AUTH: Duration = Duration::from_secs(30);
const HEARTBEAT: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_secs(10);
/// 每个连接常驻一份读缓冲和写缓冲，更长的消息会临时扩大缓冲。
const SOCKET_BUFFER: usize = 4096;
/// 每个连接等待执行的请求数，达到后暂停读取。
const QUEUE: usize = 128;
/// 每个连接同时执行的只读请求数。
const READS: usize = 8;

pub async fn serve(options: Options, db: Database) -> Result<(), Box<dyn std::error::Error>> {
    let tls = match (options.tls_cert, options.tls_key) {
        (Some(chain), Some(key)) => {
            let certs = CertificateDer::pem_file_iter(chain)?.collect::<Result<Vec<_>, _>>()?;
            let config = ServerConfig::builder_with_provider(Arc::new(
                tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(certs, PrivateKeyDer::from_pem_file(key)?)?;
            Some(TlsAcceptor::from(Arc::new(config)))
        }
        _ => None,
    };
    let limit = options.max_connections.get();
    if limit > Semaphore::MAX_PERMITS {
        return Err("max-connections too large".into());
    }
    let updates = updates::routes(std::env::var_os("CHAT_UPDATE_DIR").map(Into::into), limit)?;
    let slots = Arc::new(Semaphore::new(limit));
    let rejections = Arc::new(Semaphore::new(64));
    let listener = TcpListener::bind((options.bind, options.port.get())).await?;
    let mut next = 0;
    let stop = shutdown();
    tokio::pin!(stop);
    loop {
        let (tcp, _) = tokio::select! {
            incoming = listener.accept() => incoming?,
            _ = &mut stop => break,
        };
        if tcp.set_nodelay(true).is_err() {
            continue;
        }
        next += 1;
        let db = db.clone();
        let tls = tls.clone();
        let updates = updates.clone();
        let slot = slots.clone().try_acquire_owned().ok().map(Arc::new);
        let overflow = if slot.is_none() {
            let Ok(ticket) = rejections.clone().try_acquire_owned() else {
                continue;
            };
            Some(ticket)
        } else {
            None
        };
        tokio::spawn(async move {
            let deadline = Instant::now() + AUTH;
            let budget = if overflow.is_some() {
                Duration::from_secs(5)
            } else {
                AUTH
            };
            let app = if let Some(slot) = slot {
                let publisher = db.clone();
                let bots = db.clone();
                updates
                    .route(
                        "/api/v1/channels/{channel}/messages",
                        axum::routing::post(move |path, req| {
                            crate::publishing::post(publisher, path, req)
                        }),
                    )
                    .route(
                        "/api/v1/bot/{method}",
                        axum::routing::any(move |path, req| {
                            crate::publishing::bot_api::request(bots, path, req)
                        }),
                    )
                    .route(
                        "/health",
                        get(|| async {
                            (
                                [(header::CONTENT_TYPE, "application/json")],
                                r#"{"status":"ok"}"#,
                            )
                        }),
                    )
                    .route(
                        "/ws",
                        get(move |ws: WebSocketUpgrade| async move {
                            ws.read_buffer_size(SOCKET_BUFFER)
                                .write_buffer_size(SOCKET_BUFFER)
                                .max_message_size(MAX_REQUEST_SIZE)
                                .max_frame_size(MAX_REQUEST_SIZE)
                                .on_upgrade(move |socket| async move {
                                    let _slot = slot;
                                    exchange(socket, &db, next, deadline).await;
                                    let _ = db.run(move |s| s.disconnect(next)).await;
                                })
                        }),
                    )
            } else {
                Router::new().fallback(|| async {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        [(header::RETRY_AFTER, "1")],
                        "Service Unavailable",
                    )
                })
            };
            let _ = timeout(Duration::from_secs(1800), async move {
                let _ticket = overflow;
                if let Some(acceptor) = tls {
                    if let Ok(Ok(stream)) = timeout(budget, acceptor.accept(tcp)).await {
                        http(stream, app, budget).await;
                    }
                } else {
                    http(tcp, app, budget).await;
                }
            })
            .await;
        });
    }
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = term.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

async fn http(
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    app: Router,
    budget: Duration,
) {
    let _ = hyper::server::conn::http1::Builder::new()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(budget)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(app))
        .with_upgrades()
        .await;
}

enum Route {
    Register,
    Login,
    Account,
    Attachment,
    Session(Handler),
}

impl Route {
    fn resolve(method: &str, authenticated: bool) -> Result<Self, Error> {
        let route = match method {
            "register" => return Ok(Self::Register),
            "authenticate" | "resume_session" => return Ok(Self::Login),
            "delete_account" | "change_password" => Self::Account,
            "begin_attachment" | "query_attachment" | "confirm_attachment"
            | "finish_attachment" | "pause_attachment" | "resume_attachment"
            | "cancel_attachment" => Self::Attachment,
            _ => Self::Session(session::route(method)?),
        };
        if !authenticated {
            return Err(Error::Rpc(-32001, "Authentication required"));
        }
        Ok(route)
    }
}

async fn dispatch(db: &Database, client: &Client, method: String, p: Value) -> RpcResult {
    let id = client.id;
    let route = Route::resolve(&method, client.peer.get().is_some())?;
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    match route {
        Route::Register => account::register(db, p).await,
        Route::Login => account::authenticate(db, client, method == "resume_session", p).await,
        Route::Account => account::update(db, id, method == "delete_account", p).await,
        Route::Attachment => attachments::handle(db, id, method, p).await,
        Route::Session(Handler::Read(handler)) => {
            let peer = client.peer.get().ok_or(Error::Server)?;
            session::read(db, id, peer, move |view| handler(view, &method, &p)).await
        }
        Route::Session(Handler::Write(handler)) => {
            db.write(id, move |ctx| handler(ctx, &method, &p)).await
        }
        Route::Session(Handler::Alone(handler)) => {
            db.run(move |s| s.transaction(id, |ctx, memory| handler(ctx, memory, &method, &p)))
                .await
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Access {
    Read,
    Write,
    /// 改变登录状态的请求，与同一连接的其他请求都不重叠。
    Alone,
}

impl Access {
    fn of(method: &str) -> Self {
        match method {
            "register" | "authenticate" | "resume_session" | "logout_session"
            | "delete_account" | "change_password" => Self::Alone,
            "begin_attachment" | "query_attachment" | "confirm_attachment"
            | "finish_attachment" | "pause_attachment" | "resume_attachment"
            | "cancel_attachment" => Self::Write,
            _ => match session::route(method) {
                Ok(Handler::Write(_) | Handler::Alone(_)) => Self::Write,
                Ok(Handler::Read(_)) | Err(_) => Self::Read,
            },
        }
    }
}

/// 一个连接的请求顺序：只读请求在此前的写请求完成后并行执行，写请求依次执行。
struct Lanes<T> {
    waiting: VecDeque<(Access, T)>,
    reads: usize,
    writing: bool,
    alone: bool,
}

impl<T> Lanes<T> {
    fn new() -> Self {
        Self {
            waiting: VecDeque::new(),
            reads: 0,
            writing: false,
            alone: false,
        }
    }

    /// 取出下一个可以开始的请求。
    fn start(&mut self) -> Option<(Access, T)> {
        if self.writing || self.alone {
            return None;
        }
        let index = match self.waiting.front()?.0 {
            // 只读请求已满时，排在它们后面的写请求不必等待。
            Access::Read if self.reads == READS => self
                .waiting
                .iter()
                .position(|(access, _)| *access != Access::Read)
                .filter(|&index| self.waiting[index].0 == Access::Write)?,
            Access::Alone if self.reads > 0 => return None,
            _ => 0,
        };
        let next = self.waiting.remove(index)?;
        match next.0 {
            Access::Read => self.reads += 1,
            Access::Write => self.writing = true,
            Access::Alone => self.alone = true,
        }
        Some(next)
    }

    fn finish(&mut self, access: Access) {
        match access {
            Access::Read => self.reads -= 1,
            Access::Write => self.writing = false,
            Access::Alone => self.alone = false,
        }
    }
}

#[derive(Serialize)]
struct Success<'a> {
    id: &'a Value,
    jsonrpc: &'static str,
    result: &'a Value,
}

struct Reply {
    access: Access,
    text: String,
    logout: bool,
}

async fn process(db: &Database, client: &Client, access: Access, request: Request) -> Reply {
    let Request { id, method, params } = request;
    let ending = matches!(method.as_str(), "logout_session" | "delete_account");
    let (text, logout) = match dispatch(db, client, method, params).await {
        Ok(result) => {
            let success = Success {
                id: &id,
                jsonrpc: "2.0",
                result: &result,
            };
            let text = serde_json::to_string(&success)
                .unwrap_or_else(|_| Error::Server.response(id).to_string());
            (text, ending)
        }
        Err(error) => (error.response(id).to_string(), false),
    };
    Reply {
        access,
        text,
        logout,
    }
}

async fn exchange(mut socket: WebSocket, db: &Database, id: u64, mut deadline: Instant) {
    use session::Status;
    let (events, mut inbox) = mpsc::channel(64);
    let (close, mut closed) = watch::channel(Status::Connected);
    let client = Client {
        id,
        events,
        close,
        peer: OnceLock::new(),
    };
    let mut lanes = Lanes::new();
    let mut running = FuturesUnordered::new();
    let mut probe = None;
    let mut ping_at = Instant::now() + HEARTBEAT;
    let mut authenticated = false;
    let revoked = loop {
        while let Some((access, request)) = lanes.start() {
            // 已完成的任务要到下一个请求才释放，装箱后空闲连接只留下一个指针。
            running.push(Box::pin(process(db, &client, access, request)));
        }
        let outgoing = tokio::select! {
            biased;
            _ = closed.changed() => break *closed.borrow() == Status::Revoked,
            _ = sleep_until(deadline) => break authenticated,
            _ = sleep_until(ping_at) => {
                if probe.is_some() {
                    break false;
                }
                let nonce = axum::body::Bytes::copy_from_slice(&rand::random::<[u8; 8]>());
                ping_at = Instant::now() + GRACE;
                probe = Some(nonce.clone());
                Message::Ping(nonce)
            },
            Some(reply) = running.next() => {
                lanes.finish(reply.access);
                if let Some(peer) = client.peer.get() {
                    authenticated = true;
                    let left = (peer.login.expires - now()).max(0) as u64;
                    deadline = Instant::now() + Duration::from_millis(left);
                }
                let message = Message::text(reply.text);
                if reply.logout {
                    if !send(&mut socket, message).await {
                        return;
                    }
                    break true;
                }
                message
            },
            Some(event) = inbox.recv() => Message::Text(event),
            incoming = socket.recv(), if lanes.waiting.len() < QUEUE => {
                let input = match incoming {
                    Some(Ok(Message::Text(text))) => axum::body::Bytes::from(text),
                    Some(Ok(Message::Binary(bytes))) => bytes,
                    Some(Ok(Message::Pong(bytes))) => {
                        if probe.as_ref() == Some(&bytes) {
                            probe = None;
                            ping_at = Instant::now() + HEARTBEAT;
                        }
                        continue;
                    },
                    Some(Ok(Message::Ping(_))) => continue,
                    _ => break false,
                };
                match Request::parse(std::str::from_utf8(&input).unwrap_or_default()) {
                    Ok(Some(request)) => {
                        lanes.waiting.push_back((Access::of(&request.method), request));
                        continue;
                    }
                    Ok(None) => continue,
                    Err(response) => Message::text(response.to_string()),
                }
            }
        };
        if !send(&mut socket, outgoing).await {
            return;
        }
    };
    if revoked {
        let event = chat_protocol::notification("login_session_revoked", Value::Null);
        let _ = send(&mut socket, Message::text(event.to_string())).await;
    }
    let _ = send(&mut socket, Message::Close(None)).await;
}

async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(timeout(GRACE, socket.send(message)).await, Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn lanes(requests: &[Access]) -> Lanes<usize> {
        let mut lanes = Lanes::new();
        lanes
            .waiting
            .extend(requests.iter().enumerate().map(|(i, &access)| (access, i)));
        lanes
    }

    fn started(lanes: &mut Lanes<usize>) -> Vec<usize> {
        std::iter::from_fn(|| lanes.start())
            .map(|(_, index)| index)
            .collect()
    }

    #[test]
    fn methods_are_classified_by_their_effect() {
        for (method, access) in [
            ("sync", Access::Read),
            ("get_messages", Access::Read),
            ("get_attachment", Access::Read),
            ("unknown", Access::Read),
            ("send_message", Access::Write),
            ("begin_attachment", Access::Write),
            ("join_group", Access::Write),
            ("authenticate", Access::Alone),
            ("logout_session", Access::Alone),
        ] {
            assert_eq!(Access::of(method), access, "{method}");
        }
    }

    #[test]
    fn reads_overlap_and_a_write_passes_them_but_not_an_earlier_write() {
        use Access::*;
        let mut group = lanes(&[Read, Read, Write, Read, Write, Read]);
        assert_eq!(started(&mut group), [0, 1, 2]);
        group.finish(Read);
        assert_eq!(started(&mut group), [0; 0]);
        group.finish(Write);
        assert_eq!(started(&mut group), [3, 4]);
        group.finish(Write);
        assert_eq!(started(&mut group), [5]);

        let mut full = lanes(&[[Read; READS + 1].as_slice(), &[Write]].concat());
        let expected = (0..READS).chain([READS + 1]).collect::<Vec<_>>();
        assert_eq!(started(&mut full), expected);
    }

    proptest! {
        #[test]
        fn every_request_starts_as_soon_as_its_order_allows(
            kinds in prop::collection::vec(0..8u8, 1..60),
            picks in prop::collection::vec(any::<prop::sample::Index>(), 60)
        ) {
            let kinds = kinds
                .into_iter()
                .map(|kind| match kind {
                    0 => Access::Alone,
                    1 | 2 => Access::Write,
                    _ => Access::Read,
                })
                .collect::<Vec<_>>();
            let mut lanes = lanes(&kinds);
            let mut running = Vec::<usize>::new();
            let mut finished = vec![false; kinds.len()];
            for pick in picks {
                while let Some((access, index)) = lanes.start() {
                    prop_assert_eq!(access, kinds[index]);
                    for earlier in 0..index {
                        let overlaps = match (kinds[earlier], access) {
                            (Access::Alone, _) | (_, Access::Alone) => false,
                            (Access::Write, _) => false,
                            (Access::Read, _) => true,
                        };
                        prop_assert!(finished[earlier] || overlaps);
                    }
                    running.push(index);
                    let reads = running.iter().filter(|&&i| kinds[i] == Access::Read).count();
                    prop_assert!(reads <= READS);
                }
                if running.is_empty() {
                    break;
                }
                let index = running.swap_remove(pick.index(running.len()));
                finished[index] = true;
                lanes.finish(kinds[index]);
            }
            prop_assert!(finished.iter().all(|done| *done));
        }
    }
}
