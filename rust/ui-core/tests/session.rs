use chat_ui_core::{Action, Chat, State};
use std::time::{Duration, Instant};

fn wait(chat: &mut Chat, ready: impl Fn(&State) -> bool) {
    let start = Instant::now();
    loop {
        chat.poll();
        if ready(chat.state()) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "超时：{:?}",
            chat.state()
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn account(name: String) -> Chat {
    let server = std::env::var("CHAT_TEST_URL").unwrap();
    let mut app = Chat::at(server.clone());
    assert!(app.dispatch(Action::Login {
        server,
        username: name,
        password: "test-password".into(),
        confirmation: Some("test-password".into())
    }));
    wait(&mut app, |s| s.online);
    app
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn same_name_channels_keep_the_loaded_page_when_membership_changes() {
    let n = std::process::id();
    let mut owner = account(format!("owner{n}"));
    let mut reader = account(format!("guest{n}"));
    let title = format!("同名频道 {n}");
    for _ in 0..21 {
        let previous = owner.state().active;
        assert!(owner.dispatch(Action::Create {
            title: title.clone()
        }));
        wait(&mut owner, |s| s.owner && s.active != previous);
    }
    assert!(reader.dispatch(Action::Discover {
        query: title.clone()
    }));
    wait(&mut reader, |s| s.more_channels && s.channels.len() == 20);
    assert!(reader.dispatch(Action::MoreChannels));
    wait(&mut reader, |s| s.channels.len() == 21 && !s.more_channels);
    let id = reader.state().channels[20].id;
    assert!(reader.dispatch(Action::Subscribe { id }));
    wait(&mut reader, |s| s.active == id && s.channel);
    assert_eq!(reader.state().title, title);
    assert!(!reader.state().writable);
    assert_eq!(reader.state().channels.len(), 21);
    assert!(reader.state().channels[20].subscribed);
    assert!(reader.state().channels[..20].iter().all(|c| !c.subscribed));
    assert!(reader.dispatch(Action::Unsubscribe));
    wait(&mut reader, |s| {
        s.active == 0 && s.channels.iter().any(|c| c.id == id && !c.subscribed)
    });
    assert_eq!(reader.state().channels.len(), 21);
    assert!(reader.dispatch(Action::Subscribe { id }));
    wait(&mut reader, |s| s.active == id && s.channel);
    assert!(owner.dispatch(Action::Open { id }));
    wait(&mut owner, |s| s.active == id && s.owner);
    assert!(owner.dispatch(Action::DeleteChannel));
    wait(&mut reader, |s| {
        s.active == 0 && s.channels.len() == 20 && s.channels.iter().all(|c| c.id != id)
    });
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn two_windows() {
    let n = std::process::id();
    let mut a = account(format!("writer{n}"));
    let mut b = account(format!("reader{n}"));
    let title = format!("项目动态 {n}");
    assert!(a.dispatch(Action::Create {
        title: title.clone()
    }));
    wait(&mut a, |s| s.owner && s.writable);
    let id = a.state().active;
    wait(&mut a, |s| {
        s.channels.iter().any(|c| c.id == id && c.count == 0)
    });
    for index in 0..55 {
        assert!(a.dispatch(Action::Send {
            text: format!("第 {index} 条消息")
        }));
    }
    wait(&mut a, |s| s.messages.len() == 55);
    assert!(b.dispatch(Action::Discover {
        query: title.clone()
    }));
    wait(&mut b, |s| {
        s.channels
            .iter()
            .any(|c| c.id == id && c.title == title && c.owner == format!("writer{n}"))
    });
    assert!(b.dispatch(Action::Subscribe { id }));
    wait(&mut b, |s| {
        s.channel && s.active == id && !s.messages.is_empty()
    });
    wait(&mut a, |s| {
        s.channels.iter().any(|c| {
            c.id == id
                && c.count == 1
                && c.detail == format!("@writer{n} · @channel_{id} · 1 位订阅者")
        })
    });
    assert!(!b.state().writable);
    assert!(!b.dispatch(Action::Send {
        text: "拒绝发布".into()
    }));
    assert!(!b.dispatch(Action::DeleteChannel));
    while b.state().more_history {
        let len = b.state().messages.len();
        assert!(b.dispatch(Action::History));
        wait(&mut b, |s| s.messages.len() > len);
    }
    assert_eq!(b.state().messages.len(), 55);
    assert!(a.dispatch(Action::Send {
        text: "新公告".into()
    }));
    wait(&mut b, |s| {
        s.messages
            .last()
            .is_some_and(|m| !m.mine && m.body == "新公告")
    });
    wait(&mut b, |s| {
        s.rooms.iter().any(|r| r.id == id && r.unread > 0)
    });
    let message = b.state().messages.last().unwrap().id;
    assert!(!b.dispatch(Action::Seen {
        id: id + 1,
        message
    }));
    assert!(!b.dispatch(Action::Seen {
        id,
        message: message + 1
    }));
    assert!(b.dispatch(Action::Seen { id, message }));
    assert!(!b.dispatch(Action::Seen { id, message }));
    wait(&mut b, |s| {
        s.rooms.iter().any(|r| r.id == id && r.unread == 0)
    });
    assert!(b.dispatch(Action::Unsubscribe));
    wait(&mut b, |s| s.active == 0 && s.messages.is_empty());
    wait(&mut b, |s| {
        s.channels
            .iter()
            .any(|c| c.id == id && !c.subscribed && c.count == 0)
    });
    wait(&mut a, |s| {
        s.channels.iter().any(|c| c.id == id && c.count == 0)
    });
    assert!(a.dispatch(Action::DeleteChannel));
    wait(&mut a, |s| {
        s.active == 0 && s.rooms.iter().all(|r| r.id != id)
    });
    assert!(a.dispatch(Action::Logout));
    wait(&mut a, |s| s.user == 0 && !s.online && s.rooms.is_empty());
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn anchored_pages_resume_and_read_only_through_the_visible_row() {
    let n = std::process::id();
    let mut writer = account(format!("anchora{n}"));
    let mut reader = account(format!("anchorb{n}"));
    let title = format!("阅读进度 {n}");
    assert!(writer.dispatch(Action::Create {
        title: title.clone()
    }));
    wait(&mut writer, |s| s.owner && s.writable);
    let id = writer.state().active;
    assert!(reader.dispatch(Action::Discover { query: title }));
    wait(&mut reader, |s| s.channels.iter().any(|c| c.id == id));
    assert!(reader.dispatch(Action::Subscribe { id }));
    wait(&mut reader, |s| s.active == id && s.channel);
    assert!(reader.dispatch(Action::Create {
        title: format!("临时会话 {n}")
    }));
    wait(&mut reader, |s| s.active != id && s.owner);
    let other = reader.state().active;
    for index in 0..62 {
        assert!(writer.dispatch(Action::Send {
            text: format!("消息{index}")
        }));
    }
    wait(&mut writer, |s| s.messages.len() == 62);
    let message = |index: usize| writer.state().messages[index].id;
    wait(&mut reader, |s| {
        s.rooms.iter().any(|r| r.id == id && r.unread == 62)
    });
    assert!(reader.dispatch(Action::Open { id }));
    wait(&mut reader, |s| {
        s.active == id && s.first_unread == message(0)
    });
    assert_eq!(reader.state().anchor, message(0));
    assert!(reader.state().more_newer);
    assert!(reader.dispatch(Action::Seen {
        id,
        message: message(3)
    }));
    wait(&mut reader, |s| {
        s.rooms.iter().any(|r| r.id == id && r.unread == 58)
    });
    assert!(reader.dispatch(Action::Newer));
    assert!(!reader.dispatch(Action::Newer));
    wait(&mut reader, |s| s.messages.len() == 62 && !s.more_newer);
    reader.dispatch(Action::Viewport {
        id,
        top: message(4),
        offset: -11,
        bottom: false,
    });
    assert!(reader.dispatch(Action::Open { id: other }));
    assert!(reader.dispatch(Action::Open { id }));
    wait(&mut reader, |s| s.active == id && s.anchor == message(4));
    assert_eq!(reader.state().anchor_offset, -11);
    for index in [46, 51] {
        assert!(reader.dispatch(Action::Locate {
            id,
            message: message(index)
        }));
        wait(&mut reader, |s| s.anchor == message(index));
    }
    for index in [46, 4] {
        assert!(reader.dispatch(Action::GoBack));
        wait(&mut reader, |s| s.anchor == message(index));
    }
    assert!(!reader.state().can_go_back);
    assert_eq!(reader.state().anchor_offset, -11);
    assert!(reader.dispatch(Action::Latest));
    wait(&mut reader, |s| {
        s.anchor == 0 && !s.more_newer && s.more_history
    });
    let first = reader.state().messages[0].id;
    for top in [message(24), first] {
        reader.dispatch(Action::Viewport {
            id,
            top,
            offset: -5,
            bottom: false,
        });
    }
    assert!(!reader.dispatch(Action::History));

    wait(&mut reader, |s| s.messages.len() == 62);
    assert_eq!(reader.state().anchor, first);
    assert_eq!(reader.state().anchor_offset, -5);
    assert!(
        reader
            .state()
            .messages
            .windows(2)
            .all(|w| w[0].id < w[1].id)
    );
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn scoped_search_stops_at_boundaries_and_loads_the_next_page() {
    let mut app = account(format!("findnav{}", std::process::id()));
    assert!(app.dispatch(Action::Create {
        title: "检索测试".into()
    }));
    wait(&mut app, |s| s.owner && s.writable);
    for i in 0..52 {
        assert!(app.dispatch(Action::Send {
            text: format!("检索测试 {i}")
        }));
    }
    wait(&mut app, |s| s.messages.len() == 52);
    let ids = app
        .state()
        .messages
        .iter()
        .map(|m| m.id)
        .rev()
        .collect::<Vec<_>>();
    let key = |key: &str| Action::SearchKey { key: key.into() };
    assert!(app.dispatch(key("scope")));
    assert!(app.dispatch(Action::FilterRooms {
        query: "检索测试".into()
    }));
    wait(&mut app, |s| s.sidebar.iter().any(|row| row.key == "more"));
    assert!(!app.dispatch(key("previous")));
    assert!(app.dispatch(key("next")));
    wait(&mut app, |s| s.anchor == ids[0]);
    assert!(!app.dispatch(key("previous")));
    assert!(app.dispatch(Action::Sidebar {
        key: format!("m{}", ids[49])
    }));
    wait(&mut app, |s| s.anchor == ids[49]);
    assert!(app.dispatch(key("next")));
    assert!(!app.dispatch(key("next")));
    wait(&mut app, |s| {
        s.sidebar.iter().any(|r| r.key == format!("m{}", ids[51]))
    });
    assert_eq!(app.state().anchor, ids[49]);
    for (key_name, index) in [("next", 50), ("previous", 49), ("next", 50), ("next", 51)] {
        assert!(app.dispatch(key(key_name)));
        wait(&mut app, |s| s.anchor == ids[index]);
    }
    assert!(!app.dispatch(key("next")));
    assert!(app.dispatch(Action::DeleteChannel));
    wait(&mut app, |s| s.active == 0);
    assert!(app.state().sidebar.iter().all(|row| row.key != "scope"));
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn reading_in_one_window_clears_the_badge_in_the_accounts_other_window() {
    let n = std::process::id();
    let mut writer = account(format!("syncw{n}"));
    let mut first = account(format!("syncr{n}"));
    let server = std::env::var("CHAT_TEST_URL").unwrap();
    let mut second = Chat::at(server.clone());
    assert!(second.dispatch(Action::Login {
        server,
        username: format!("syncr{n}"),
        password: "test-password".into(),
        confirmation: None,
    }));
    wait(&mut second, |s| s.online);
    let title = format!("同步已读 {n}");
    assert!(writer.dispatch(Action::Create {
        title: title.clone()
    }));
    wait(&mut writer, |s| s.owner && s.writable);
    let id = writer.state().active;
    assert!(first.dispatch(Action::Discover { query: title }));
    wait(&mut first, |s| s.channels.iter().any(|c| c.id == id));
    assert!(first.dispatch(Action::Subscribe { id }));
    wait(&mut first, |s| s.active == id && s.channel);
    assert!(writer.dispatch(Action::Send {
        text: "新公告".into()
    }));
    let unread = |s: &State, count| s.rooms.iter().any(|r| r.id == id && r.unread == count);
    wait(&mut first, |s| !s.messages.is_empty() && unread(s, 1));
    wait(&mut second, |s| unread(s, 1));
    // 等收到消息引起的刷新全部结束，确保清零来自另一窗口的已读。
    let settled = Instant::now() + Duration::from_secs(1);
    wait(&mut second, |_| Instant::now() > settled);
    let message = first.state().messages.last().unwrap().id;
    assert!(first.dispatch(Action::Seen { id, message }));
    wait(&mut second, |s| unread(s, 0));
}
