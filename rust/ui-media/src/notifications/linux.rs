use super::*;
use crate::desktop::ActivationToken;
use futures_lite::StreamExt;
use std::collections::HashMap;
use tokio::{sync::mpsc, time::timeout};
use zbus::{Connection, Proxy, names::OwnedUniqueName};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const CALL_LIMIT: Duration = Duration::from_secs(4);

pub(super) fn deliver(alert: Alert) {
    if cfg!(test) || std::env::var_os("CHAT_DISABLE_DESKTOP_NOTIFICATIONS").is_some() {
        return;
    }
    static WORKER: OnceLock<Option<mpsc::Sender<Alert>>> = OnceLock::new();
    if let Some(tx) = WORKER.get_or_init(|| {
        let (tx, mut rx) = mpsc::channel::<Alert>(LIMIT);
        crate::desktop::runtime()?.spawn(async move {
            while let Some(first) = rx.recv().await {
                let _ = serve(first, &mut rx).await;
            }
        });
        Some(tx)
    }) {
        let _ = tx.try_send(alert);
    }
}

struct Active {
    owner: OwnedUniqueName,
    scope: Weak<Wakeup>,
    token: Option<ActivationToken>,
}

async fn post(proxy: &Proxy<'_>, alert: Alert) -> zbus::Result<(u32, Active)> {
    let body = alert
        .body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    // 与 Qt 客户端使用同一组参数，桌面环境对两者的显示和分组相同。
    let hints = HashMap::from([
        ("urgency", zbus::Variant::from(1u8)),
        (
            "desktop-entry",
            zbus::Variant::from(crate::desktop::APPLICATION),
        ),
    ]);
    let reply = proxy
        .call_method(
            "Notify",
            &(
                "chat_qt",
                0u32,
                "dialog-information",
                alert.title,
                body,
                ["default", "显示 Chat"].as_slice(),
                hints,
                10_000i32,
            ),
        )
        .await?;
    let id = reply.body().deserialize::<u32>()?;
    let owner = reply
        .header()
        .sender()
        .ok_or(zbus::Error::MissingField)?
        .to_owned();
    Ok((
        id,
        Active {
            owner: owner.into(),
            scope: alert.scope,
            token: None,
        },
    ))
}

async fn close(bus: &Connection, id: u32, active: Active) {
    // 通知编号只在一次服务生命周期内有效，撤销请求必须发给原服务进程。
    let _ = timeout(
        CALL_LIMIT,
        bus.call_method(
            Some(active.owner.as_str()),
            PATH,
            Some(SERVICE),
            "CloseNotification",
            &id,
        ),
    )
    .await;
}

async fn serve(first: Alert, rx: &mut mpsc::Receiver<Alert>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let proxy = Proxy::new(&bus, SERVICE, PATH, SERVICE).await?;
    let mut signals = proxy.receive_all_signals().await?;
    let mut active = HashMap::<u32, Active>::new();
    let mut sweep = tokio::time::interval(Duration::from_millis(500));
    let mut next = Some(first);
    loop {
        if let Some(alert) = next.take()
            && alert.queued.elapsed() < EXPIRY
            && alert.scope.strong_count() > 0
        {
            if active.len() >= LIMIT
                && let Some(&id) = active.keys().next()
            {
                close(&bus, id, active.remove(&id).unwrap()).await;
            }
            if let Ok(Ok((id, entry))) = timeout(CALL_LIMIT, post(&proxy, alert)).await {
                active.insert(id, entry);
            }
        }
        tokio::select! {
            alert = rx.recv() => {
                let Some(alert) = alert else { return Ok(()) };
                next = Some(alert);
            }
            message = signals.next() => {
                let Some(msg) = message else {return Ok(())};
                let header = msg.header();
                let Some(owner) = header.sender() else { continue };
                let Some((id, event)) = NotificationEvent::parse(&msg) else { continue };
                handle_event(&mut active, owner.as_str(), id, event);
            }
            _ = sweep.tick(), if !active.is_empty() => {
                let expired = active.extract_if(|_, item| item.scope.strong_count() == 0).collect::<Vec<_>>();
                for (id, item) in expired {
                    close(&bus, id, item).await;
                }
            }
        }
    }
}

enum NotificationEvent {
    Token(String),
    Activate,
    Close,
}

impl NotificationEvent {
    fn parse(msg: &zbus::Message) -> Option<(u32, Self)> {
        match msg.header().member()?.as_str() {
            "ActivationToken" => {
                let (id, token) = msg.body().deserialize().ok()?;
                Some((id, Self::Token(token)))
            }
            "ActionInvoked" => {
                let body = msg.body();
                let (id, action) = body.deserialize::<(u32, &str)>().ok()?;
                (action == "default").then_some((id, Self::Activate))
            }
            "NotificationClosed" => {
                let (id, _) = msg.body().deserialize::<(u32, u32)>().ok()?;
                Some((id, Self::Close))
            }
            _ => None,
        }
    }
}

fn handle_event(
    active: &mut HashMap<u32, Active>,
    sender: &str,
    id: u32,
    event: NotificationEvent,
) {
    let Some(item) = active.get_mut(&id) else {
        return;
    };
    if item.owner.as_str() != sender {
        return;
    }
    if let NotificationEvent::Token(value) = event {
        item.token = ActivationToken::new(value);
        return;
    }
    if matches!(event, NotificationEvent::Activate)
        && let Some(scope) = item.scope.upgrade()
    {
        *scope.lock().unwrap() = Some(WindowAction::Show(item.token.take()));
    }
    active.remove(&id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_original_notification_can_consume_its_token_once() {
        let scope = Arc::new(Wakeup::default());
        let mut active = [7, 8]
            .map(|id| {
                (
                    id,
                    Active {
                        owner: ":1.4".try_into().unwrap(),
                        scope: Arc::downgrade(&scope),
                        token: None,
                    },
                )
            })
            .into();
        let token = |s: &str| NotificationEvent::Token(s.into());
        handle_event(&mut active, ":1.4", 7, token("original"));
        handle_event(&mut active, ":1.5", 7, token("wrong owner"));
        handle_event(&mut active, ":1.5", 7, NotificationEvent::Activate);
        handle_event(&mut active, ":1.4", 8, token("closed"));
        handle_event(&mut active, ":1.4", 8, NotificationEvent::Close);
        handle_event(&mut active, ":1.4", 8, NotificationEvent::Activate);
        assert!(scope.lock().unwrap().is_none());
        handle_event(&mut active, ":1.4", 7, NotificationEvent::Activate);
        assert_eq!(
            scope.lock().unwrap().take(),
            Some(WindowAction::Show(ActivationToken::new("original".into())))
        );
        handle_event(&mut active, ":1.4", 7, NotificationEvent::Activate);
        assert!(scope.lock().unwrap().is_none());
    }
}
