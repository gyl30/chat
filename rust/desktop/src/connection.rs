//! 断线后的提示：短暂中断不打扰，超过一秒才显示，恢复后再停留片刻。
use super::*;
use chat_client::{Ending, Progress};
use std::time::Duration;

const QUIET: Duration = Duration::from_secs(1);
const RECOVERED: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, Debug)]
enum Step {
    Connecting,
    Restoring,
    Waiting(Instant),
}

/// 从断线到恢复的过程，与 Qt 的 reconnect_controller 相同。
#[derive(Clone, Copy, Debug, Default)]
pub struct Recovery {
    lost: Option<(Instant, Step)>,
    /// 提示已经出现过，恢复后要告诉用户。
    shown: bool,
    restored: Option<Instant>,
}

impl Recovery {
    pub(super) fn begin(&mut self, now: Instant) {
        if self.lost.is_none() {
            *self = Self {
                lost: Some((now, Step::Connecting)),
                ..Self::default()
            };
        }
    }

    pub(super) fn progress(&mut self, progress: Progress, now: Instant) {
        let Some((_, step)) = &mut self.lost else {
            return;
        };
        *step = match progress {
            Progress::Connecting => Step::Connecting,
            Progress::Registering | Progress::SigningIn => Step::Restoring,
            Progress::Waiting(seconds) => {
                self.shown = true;
                Step::Waiting(now + Duration::from_secs(seconds))
            }
        };
    }

    pub(super) fn finish(&mut self, now: Instant) {
        if self.lost.take().is_some() {
            self.restored = self.shown.then_some(now);
            self.shown = false;
        }
    }

    pub(super) fn status(&mut self, now: Instant) -> Connection {
        let Some((since, step)) = self.lost else {
            let recent = |at: Instant| now.duration_since(at) < RECOVERED;
            return if self.restored.is_some_and(recent) {
                Connection::Restored
            } else {
                self.restored = None;
                Connection::Online
            };
        };
        self.shown |= now.duration_since(since) >= QUIET;
        match step {
            _ if !self.shown => Connection::Online,
            Step::Connecting => Connection::Connecting,
            Step::Restoring => Connection::Restoring,
            Step::Waiting(until) => {
                let left = until.saturating_duration_since(now);
                Connection::Waiting {
                    seconds: (left.as_millis().div_ceil(1000) as u64).max(1),
                }
            }
        }
    }

    pub(super) fn active(&self) -> bool {
        self.lost.is_some() || self.restored.is_some()
    }
}

/// 会话结束后登录页显示的文字，以及它是否为错误。
pub(super) fn farewell(ending: Ending) -> (String, bool) {
    match ending {
        Ending::Quit => (String::new(), false),
        Ending::Unconfirmed(reason) => (format!("已退出本机，但服务器未确认注销：{reason}"), false),
        Ending::Revoked => ("登录已在其他设备退出或失效，请重新登录".into(), false),
        Ending::Deleted => ("账号已注销".into(), false),
        Ending::ResumeFailed(reason) => (format!("重新登录失败：{reason}"), false),
        Ending::Expired => ("登录状态已失效，请重新登录".into(), false),
        Ending::Failed(reason) => (reason, true),
    }
}

impl App {
    pub(super) fn refresh_connection(&mut self) {
        self.connection = self.recovery.status(Instant::now());
    }

    pub(super) fn connection_ticks(&self) -> Subscription<Action> {
        if self.recovery.active() {
            iced::time::every(Duration::from_millis(100)).map(|_| Action::ConnectionTick)
        } else {
            Subscription::none()
        }
    }

    pub(super) fn connection_progress(&mut self, progress: Progress) {
        if self.user != 0 {
            self.recovery.progress(progress, Instant::now());
            self.refresh_connection();
            return;
        }
        if progress == Progress::SigningIn && !self.account.registering() {
            self.account.forget_password();
        }
        self.show_status(match progress {
            Progress::Connecting | Progress::Waiting(_) => "正在连接…",
            Progress::Registering => "正在注册…",
            Progress::SigningIn => "正在登录…",
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_interruptions_stay_silent_and_failures_count_down() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut recovery = Recovery::default();
        recovery.begin(start);
        recovery.progress(Progress::Connecting, start);
        assert_eq!(recovery.status(at(900)), Connection::Online);
        recovery.finish(at(950));
        assert_eq!(recovery.status(at(950)), Connection::Online);
        assert!(!recovery.active());

        recovery.begin(start);
        assert_eq!(recovery.status(at(1000)), Connection::Connecting);
        recovery.progress(Progress::Waiting(2), at(1100));
        assert_eq!(
            recovery.status(at(1100)),
            Connection::Waiting { seconds: 2 }
        );
        assert_eq!(
            recovery.status(at(2200)),
            Connection::Waiting { seconds: 1 }
        );
        recovery.begin(at(2300));
        recovery.progress(Progress::SigningIn, at(3200));
        assert_eq!(recovery.status(at(3200)), Connection::Restoring);
        recovery.finish(at(3300));
        assert_eq!(recovery.status(at(4400)), Connection::Restored);
        assert_eq!(recovery.status(at(4500)), Connection::Online);
        assert!(!recovery.active());
    }

    #[test]
    fn a_failed_attempt_is_reported_at_once() {
        let start = Instant::now();
        let mut recovery = Recovery::default();
        recovery.begin(start);
        recovery.progress(Progress::Waiting(1), start);
        assert_eq!(recovery.status(start), Connection::Waiting { seconds: 1 });
    }
}
