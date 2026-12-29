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
use futures_util::{StreamExt, stream};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use serde::Serialize;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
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
    let slots = Arc::new(Semaphore::new(limit));
    let rejections = Arc::new(Semaphore::new(64));
    let listener = TcpListener::bind(("0.0.0.0", options.port.get())).await?;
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
                Router::new()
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
            let _ = timeout(budget, async move {
                let _ticket = overflow;
                if let Some(acceptor) = tls {
                    if let Ok(stream) = acceptor.accept(tcp).await {
                        http(stream, app).await;
                    }
                } else {
                    http(tcp, app).await;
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
) {
    let _ = hyper::server::conn::http1::Builder::new()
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

async fn dispatch(db: &Database, client: &mut Client, method: String, p: Value) -> RpcResult {
    let id = client.id;
    let route = Route::resolve(&method, client.peer.is_some())?;
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    match route {
        Route::Register => account::register(db, p).await,
        Route::Login => account::authenticate(db, client, method == "resume_session", p).await,
        Route::Account => account::update(db, id, method == "delete_account", p).await,
        Route::Attachment => attachments::handle(db, id, method, p).await,
        Route::Session(Handler::Read(handler)) => {
            let peer = client.peer.as_ref().ok_or(Error::Server)?;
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

#[derive(Serialize)]
struct Success<'a> {
    id: &'a Value,
    jsonrpc: &'static str,
    result: &'a Value,
}

struct Reply {
    text: String,
    expires: Option<i64>,
    logout: bool,
}

async fn process(db: &Database, client: &mut Client, input: &[u8]) -> Option<Reply> {
    let mut logout = false;
    let text = match Request::parse(std::str::from_utf8(input).unwrap_or_default()) {
        Err(response) => response.to_string(),
        Ok(None) => return None,
        Ok(Some(Request { id, method, params })) => {
            let ending = matches!(method.as_str(), "logout_session" | "delete_account");
            match dispatch(db, client, method, params).await {
                Ok(result) => {
                    logout = ending;
                    let success = Success {
                        id: &id,
                        jsonrpc: "2.0",
                        result: &result,
                    };
                    serde_json::to_string(&success).ok()?
                }
                Err(error) => error.response(id).to_string(),
            }
        }
    };
    Some(Reply {
        text,
        expires: client.peer.as_ref().map(|peer| peer.login.expires),
        logout,
    })
}

async fn exchange(mut socket: WebSocket, db: &Database, id: u64, mut deadline: Instant) {
    use session::Status;
    let (events, mut inbox) = mpsc::channel(64);
    let (close, mut closed) = watch::channel(Status::Connected);
    let client = Client {
        id,
        events,
        close,
        peer: None,
    };
    let (enqueue, requests) = mpsc::channel::<axum::body::Bytes>(128);
    let results = stream::unfold(
        (client, requests),
        |(mut client, mut requests)| async move {
            while let Some(input) = requests.recv().await {
                if let Some(reply) = process(db, &mut client, &input).await {
                    return Some((reply, (client, requests)));
                }
            }
            None
        },
    );
    tokio::pin!(results);
    let mut probe = None;
    let mut ping_at = Instant::now() + HEARTBEAT;
    let mut authenticated = false;
    let revoked = loop {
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
            Some(reply) = results.next() => {
                if let Some(expires) = reply.expires {
                    authenticated = true;
                    deadline = Instant::now() + Duration::from_millis((expires - now()).max(0) as u64);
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
            incoming = socket.recv(), if enqueue.capacity() > 0 => {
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
                if enqueue.try_send(input).is_err() {
                    break false;
                }
                continue;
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
