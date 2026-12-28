use crate::{Action, Chat, State};
use std::time::{Duration, Instant};

pub(crate) fn account(prefix: &str) -> Chat {
    let server = std::env::var("CHAT_TEST_URL").unwrap();
    let mut chat = Chat::at(server.clone());
    assert!(chat.dispatch(Action::Login {
        server,
        username: format!("{prefix}{}", std::process::id()),
        password: "test-password".into(),
        confirmation: Some("test-password".into()),
    }));
    wait(&mut chat, |s| s.online);
    chat
}

#[track_caller]
pub(crate) fn wait(chat: &mut Chat, ready: impl Fn(&State) -> bool) {
    let start = Instant::now();
    loop {
        chat.poll();
        if ready(chat.state()) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "等待超时 {} {:?}",
            chat.state.notice,
            chat.state.tools
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[track_caller]
pub(crate) fn click(chat: &mut Chat, label: &str) {
    let page = &chat.state.tools;
    let index = page.rows.iter().position(|row| row.label == label).unwrap();
    assert!(chat.dispatch(Action::ToolClick {
        generation: page.generation,
        index: index as i32
    }));
}
