use super::*;

#[cfg(target_os = "macos")]
mod native;

#[cfg(target_os = "macos")]
pub(super) fn run(rx: std::sync::mpsc::Receiver<Alert>) {
    // UNUserNotificationCenter 在没有 bundle identifier 的进程中会触发系统异常。
    let bundled = objc2::rc::autoreleasepool(|_| {
        objc2_foundation::NSBundle::mainBundle()
            .bundleIdentifier()
            .is_some()
    });
    if bundled {
        native::run(rx);
    } else {
        let mut listeners = Vec::new();
        for alert in rx {
            unbundled_banner(&mut listeners, alert);
        }
    }
}

struct Active(VecDeque<(String, Weak<Wakeup>)>);

impl Active {
    fn register(&mut self, id: String, scope: Weak<Wakeup>) -> Option<String> {
        self.0.push_back((id, scope));
        if self.0.len() > LIMIT {
            return self.0.pop_front().map(|(id, _)| id);
        }
        None
    }

    fn is_live(&self, id: &str) -> bool {
        self.0
            .iter()
            .any(|(key, scope)| key == id && scope.strong_count() > 0)
    }

    fn expire(&mut self) -> Vec<String> {
        let mut removed = Vec::new();
        self.0.retain_mut(|(id, scope)| {
            if scope.strong_count() == 0 {
                removed.push(std::mem::take(id));
                return false;
            }
            true
        });
        removed
    }

    fn respond(&mut self, id: &str, clicked: bool) {
        if let Some(index) = self.0.iter().position(|(key, _)| key == id)
            && let Some((_, scope)) = self.0.remove(index)
            && clicked
            && let Some(scope) = scope.upgrade()
        {
            *scope.lock().unwrap() = Some(WindowAction::Show(None));
        }
    }
}

#[cfg(target_os = "macos")]
fn unbundled_banner(listeners: &mut Vec<std::thread::JoinHandle<()>>, alert: Alert) {
    if !alert.is_current() {
        return;
    }
    let Ok(handle) = notify_rust::Notification::new()
        .appname("Chat")
        .summary(&alert.title)
        .body(&alert.body)
        .show()
    else {
        return;
    };
    let scope = alert.scope;
    // 原生响应接口会阻塞到通知被操作或过期。限制并发等待，超出时仍显示通知。
    listeners.retain(|listener| !listener.is_finished());
    if listeners.len() >= 8 {
        return;
    }
    let listener = std::thread::Builder::new()
        .name("chat-notice-click".into())
        .spawn(move || {
            let _ = handle.wait_for_response(|response: &notify_rust::NotificationResponse| {
                if response.is_default_action()
                    && let Some(scope) = scope.upgrade()
                {
                    *scope.lock().unwrap() = Some(WindowAction::Show(None));
                }
            });
        });
    if let Ok(listener) = listener {
        listeners.push(listener);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_does_not_revive_old_alerts() {
        let session = Arc::<Wakeup>::default();
        let mut alert = Alert {
            title: "Chat".into(),
            body: "消息".into(),
            scope: Arc::downgrade(&session),
            queued: Instant::now(),
        };
        assert!(alert.is_current());
        alert.queued -= EXPIRY;
        assert!(!alert.is_current());
        alert.queued = Instant::now();
        drop(session);
        assert!(!alert.is_current());
    }

    #[test]
    fn clicks_are_per_banner_and_consumed_once() {
        let mut active = Active(VecDeque::new());
        let session = Arc::<Wakeup>::default();
        for n in 1..=LIMIT {
            assert!(
                active
                    .register(n.to_string(), Arc::downgrade(&session))
                    .is_none()
            );
        }
        for id in ["9", "1", &LIMIT.to_string()] {
            active.respond(id, true);
            assert!(matches!(
                session.lock().unwrap().take(),
                Some(WindowAction::Show(None))
            ));
            active.respond(id, true);
            assert!(session.lock().unwrap().is_none());
        }
        active.respond("2", false);
        active.respond("2", true);
        assert!(session.lock().unwrap().is_none());
    }

    #[test]
    fn remove_only_evicted_or_invalidated_notifications() {
        let mut active = Active(VecDeque::new());
        let old = Arc::<Wakeup>::default();
        let current = Arc::<Wakeup>::default();
        active.register("oldest".into(), Arc::downgrade(&old));
        active.register("stale".into(), Arc::downgrade(&old));
        for n in 2..LIMIT {
            active.register(n.to_string(), Arc::downgrade(&current));
        }
        assert_eq!(
            active
                .register("new".into(), Arc::downgrade(&current))
                .as_deref(),
            Some("oldest")
        );
        active.respond("oldest", true);
        assert!(old.lock().unwrap().is_none());
        drop(old);
        assert!(!active.is_live("stale"));
        assert!(active.is_live("new"));
        assert_eq!(active.expire(), ["stale"]);
        active.respond("stale", true);
        assert!(current.lock().unwrap().is_none());
        active.respond("new", true);
        assert!(matches!(
            current.lock().unwrap().take(),
            Some(WindowAction::Show(None))
        ));
    }
}
