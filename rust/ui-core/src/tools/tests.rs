use super::*;
use crate::test_support::click;

fn window() -> Chat {
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.online = true;
    assert!(c.dispatch(Action::Tools));
    c
}

#[test]
fn old_buttons_and_responses_cannot_target_another_page_or_session() {
    let mut c = window();
    let generation = c.state.tools.generation;
    let (tx, rx) = oneshot::channel();
    c.wait_for(rx, |_, _: ()| panic!("过期回调"), false);
    assert!(!c.dispatch(Action::ToolClick {
        generation,
        index: 1
    }));
    tx.send(Ok(())).unwrap();
    assert!(c.dispatch(Action::ToolClose { generation }));
    assert!(!c.poll_tools());
    assert!(c.dispatch(Action::Tools));
    assert!(!c.dispatch(Action::ToolClick {
        generation,
        index: 1
    }));
    let generation = c.state.tools.generation;
    c.event(Event::LoggedOut("已退出".into()));
    c.state.user = 2;
    c.state.online = true;
    assert!(c.dispatch(Action::Tools));
    assert!(!c.dispatch(Action::ToolBack { generation }));
    assert!(!c.dispatch(Action::ToolClick {
        generation: c.state.tools.generation,
        index: -1
    }));
    c.event(Event::Offline);
    assert!(c.state.tools.title.is_empty());
}

#[test]
fn back_restores_edits_without_restoring_passwords() {
    let mut c = window();
    let mut p = Page::new("资料");
    let name = p.field("昵称", "默认");
    let secret = p.secret("密码");
    c.show_tool(p);
    let generation = c.state.tools.generation;
    for (index, text) in [(name, "新昵称"), (secret, "test-secret")] {
        c.dispatch(Action::ToolInput {
            generation,
            index: index as i32,
            text: text.into(),
        });
    }
    assert!(
        !serde_json::to_string(c.state())
            .unwrap()
            .contains("test-secret")
    );
    c.show_tool(Page::new("确认"));
    assert!(c.dispatch(Action::ToolBack {
        generation: c.state.tools.generation
    }));
    assert_eq!(c.state.tools.rows[name].detail, "新昵称");
    assert!(c.tools.history.last().unwrap().inputs[secret].is_empty());
}

#[test]
fn tools_do_not_emit_chat_commands_and_drop_when_room_disappears() {
    let mut c = window();
    c.set_active(7);
    c.state.writable = true;
    assert!(c.dispatch(Action::Tools));
    assert!(!c.dispatch(Action::Edit {
        id: 7,
        text: "secret".into()
    }));
    assert!(c.state.draft.is_empty());
    c.event(Event::Notification(
        "conversation".into(),
        json!({"conversation":7,"removed":true}),
    ));
    assert_eq!(c.state.active, 0);
    assert!(c.state.tools.rows.is_empty());
}

#[test]
fn expired_mutes_also_enable_forwarding_and_replies() {
    assert!(!Posting::ReadOnly.writable());
    assert!(!Posting::MutedUntil(Instant::now() + std::time::Duration::from_secs(60)).writable());
    assert!(Posting::MutedUntil(Instant::now()).writable());
}

#[test]
fn open_menu_follows_late_channel_membership_without_exposing_posting() {
    let mut chat = window();
    chat.set_active(7);
    assert!(chat.dispatch(Action::Tools));
    let has = |c: &Chat, label: &str| c.state.tools.rows.iter().any(|r| r.label == label);
    assert!(!has(&chat, "消息操作"));
    let first = chat.state.tools.generation;
    chat.state
        .rooms
        .push(Room::parse(&json!({"kind":"channel","id":7,"username":"公开频道"})).unwrap());
    chat.sync_room();
    assert!(has(&chat, "消息操作"));
    assert!(!has(&chat, "撰写消息"));
    assert!(!chat.dispatch(Action::ToolClick {
        generation: first,
        index: 2
    }));
    let next = chat.state.tools.generation;
    chat.sync_room();
    assert_eq!(chat.state.tools.generation, next);
}

#[test]
fn only_review_live_links_and_show_the_normalized_target() {
    let mut c = window();
    c.set_active(7);
    let v = json!({"id":42, "from":2, "conversation":7, "markdown":true, "text":"[打开](HTTPS://EXAMPLE.ORG) [本地](file:///tmp)"});
    c.state.messages.push(Message::parse(&v, 1).unwrap());
    assert_eq!(c.state.messages[0].body, "打开 本地");
    assert!(!c.dispatch(Action::ReviewLink { id: 42, index: 1 }));
    assert!(c.dispatch(Action::ReviewLink { id: 42, index: 0 }));
    assert_eq!(c.state.tools.rows[0].detail, "https://example.org/");
    c.close_tools();
    c.state.messages[0].apply_update(&json!({"id":42, "deleted":true}));
    assert_eq!(c.state.messages[0].body, "消息已撤回");
    assert!(!c.dispatch(Action::ReviewLink { id: 42, index: 0 }));
}

#[test]
fn open_outbox_updates_actions_when_messages_start_and_finish_sending() {
    use chat_client::{OutboxState, Pending};
    let mut chat = window();
    chat.state
        .rooms
        .push(Room::parse(&json!({"id":2,"kind":"group"})).unwrap());
    chat.queue();
    let item = |id, state| Pending {
        id,
        params: json!({"conversation":2,"bundle":[12,13]}),
        state,
        created: None,
    };
    chat.event(Event::Outbox(vec![item(7, OutboxState::Queued)]));
    let rows = &chat.state.tools.rows;
    assert_eq!(rows[0].label, "等待发送");
    assert_eq!(rows[0].detail, "[合并转发] 2 条消息");
    assert_eq!(rows[1].label, "移除待发送消息");
    let old = Action::ToolClick {
        generation: chat.state.tools.generation,
        index: 1,
    };
    chat.event(Event::Outbox(vec![item(8, OutboxState::Queued)]));
    assert!(!chat.dispatch(old));
    chat.event(Event::Outbox(vec![item(8, OutboxState::Sending)]));
    assert_eq!(chat.state.tools.rows.len(), 1);
    assert_eq!(chat.state.tools.rows[0].label, "正在发送");
    chat.event(Event::Outbox(vec![item(
        8,
        OutboxState::Failed("已拒绝".into()),
    )]));
    assert!(chat.state.tools.rows[0].label.starts_with("重试"));
    chat.state.rooms[0].posting = Posting::ReadOnly;
    chat.sync_room();
    assert_eq!(chat.state.tools.rows[0].label, "已拒绝");
    assert_eq!(chat.state.tools.rows[1].label, "移除失败消息");
    chat.event(Event::Outbox(vec![]));
    assert_eq!(chat.state.tools.rows[0].label, "暂无草稿或待发送消息");
}

#[test]
fn retry_checks_the_failed_messages_room_at_click_time() {
    let mut chat = Chat::default();
    chat.state.online = true;
    chat.state.active = 1;
    for id in [1, 2] {
        chat.state
            .rooms
            .push(Room::parse(&json!({"id":id,"kind":"group"})).unwrap());
    }
    chat.outbox.push(chat_client::Pending {
        id: 7,
        params: json!({"conversation":2,"text":"待重试"}),
        state: chat_client::OutboxState::Failed("失败".into()),
        created: None,
    });
    chat.queue();
    let retry = Action::ToolClick {
        generation: chat.state.tools.generation,
        index: 0,
    };
    chat.state.rooms[1].posting = Posting::ReadOnly;
    assert!(chat.dispatch(retry.clone()));
    assert_eq!(chat.state.tools.error, "目标会话当前无法发言");
    chat.outbox.clear();
    assert!(chat.dispatch(retry));
    assert_eq!(chat.state.tools.error, "待发送消息已更新，请重新打开发件箱");
}

#[test]
fn shift_selection_skips_retractions_and_mixed_selection_cannot_forward() {
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.active = 4;
    for id in 1..=4 {
        c.state.messages.push(
            Message::parse(
                &json!({"id":id,"conversation":4,"from":1,"deleted":id==2,
            "content":if id==3 {"poll"} else {"message"},"text":"正文"}),
                1,
            )
            .unwrap(),
        );
    }
    assert!(c.select_message(1, false));
    assert!(!c.select_message(2, false));
    assert!(c.select_message(4, true));
    assert_eq!(c.state.selected, [1, 3, 4]);
    assert!(c.selection_menu());
    assert!(
        c.state
            .tools
            .rows
            .iter()
            .all(|r| r.kind != ToolKind::Button || !r.label.contains("转发"))
    );
    c.event(Event::Notification(
        "message_updated".into(),
        json!({"id":3,"conversation":4,"deleted":true}),
    ));
    assert_eq!(c.state.selected, [1, 4]);
    assert!(c.selection_menu());
    assert!(c.state.tools.rows.iter().any(|r| r.label == "合并转发"));
}

#[test]
fn up_edits_the_last_own_message_without_skipping_an_attachment() {
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.online = true;
    c.state.active = 7;
    c.state.writable = true;
    let parse = |value| Message::parse(&value, 1).unwrap();
    c.state.messages = vec![
        parse(json!({"id":1,"from":1,"content":"message","markdown":true,"text":"**原文**"})),
        parse(json!({"id":2,"from":1,"deleted":true})),
        parse(json!({"id":3,"from":2,"content":"message","text":"收到"})),
    ];
    assert!(c.dispatch(Action::ReplyTo { message: 3 }));
    assert!(!c.dispatch(Action::EditLast));
    assert!(c.dispatch(Action::Escape));
    assert!(c.dispatch(Action::EditLast));
    assert_eq!(c.state.tools.title, "编辑消息");
    assert_eq!(c.state.tools.rows[0].detail, "**原文**");
    c.close_tools();
    c.state.messages.push(parse(
        json!({"id":4,"from":1,"content":"message","attachment":{"filename":"a.txt"}}),
    ));
    assert!(!c.dispatch(Action::EditLast));
    assert!(c.dispatch(Action::SelectMessage {
        message: 1,
        extend: false
    }));
    assert!(c.dispatch(Action::Escape));
    assert!(c.state.selected.is_empty());
    assert_eq!(c.state.active, 7);
    assert!(c.dispatch(Action::Edit {
        id: 7,
        text: "草稿".into()
    }));
    assert!(!c.dispatch(Action::EditLast));
    assert!(c.dispatch(Action::Escape));
    assert_eq!(c.state.active, 0);
    c.set_active(7);
    assert_eq!(c.state.draft, "草稿");
}

#[test]
fn editing_a_message_offers_a_multiline_field_that_keeps_line_breaks() {
    let mut c = window();
    c.close_tools();
    c.state.active = 7;
    c.state.writable = true;
    c.state.messages = vec![
        Message::parse(
            &json!({"id":1,"from":1,"content":"message","text":"第一行\n第二行"}),
            1,
        )
        .unwrap(),
    ];
    assert!(c.dispatch(Action::EditLast));
    // 各界面按类型名选择控件，单行输入框会删除换行。
    let row = |c: &Chat| serde_json::to_value(&c.state.tools.rows[0]).unwrap();
    assert_eq!(
        row(&c),
        json!({"kind":"text","label":"消息内容","detail":"第一行\n第二行"})
    );
    c.dispatch(Action::ToolInput {
        generation: c.state.tools.generation,
        index: 0,
        text: "第一行\n\n第三行".into(),
    });
    c.show_tool(Page::new("确认覆盖消息"));
    assert!(c.dispatch(Action::ToolBack {
        generation: c.state.tools.generation,
    }));
    assert_eq!(row(&c)["detail"], "第一行\n\n第三行");
}

#[test]
fn quick_reply_respects_selection_content_and_write_access() {
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.active = 7;
    c.state.writable = true;
    let parse = |value| Message::parse(&value, 1).unwrap();
    c.state.messages = vec![
        parse(json!({"id":1,"from":2,"content":"message","text":"第一行\n第二行"})),
        parse(json!({"id":2,"from":2,"content":"message","deleted":true})),
        parse(json!({"id":3,"from":2,"content":"message","attachment":{"media_type":"image/png"}})),
    ];
    assert!(c.dispatch(Action::Edit {
        id: 7,
        text: "草稿".into()
    }));
    for message in [2, 3, 4] {
        assert!(!c.dispatch(Action::QuickReply { message }));
    }
    assert!(!c.dispatch(Action::ReplyTo { message: 2 }));
    c.state.selected.push(1);
    assert!(!c.dispatch(Action::QuickReply { message: 1 }));
    c.state.selected.clear();
    c.state.writable = false;
    assert!(!c.dispatch(Action::QuickReply { message: 1 }));
    c.state.writable = true;
    assert!(c.dispatch(Action::QuickReply { message: 1 }));
    assert!(c.state.reply_preview.contains("第一行 第二行"));
    assert!(c.dispatch(Action::Escape));
    assert_eq!(c.state.active, 7);
    assert_eq!(c.state.draft, "草稿");
    assert!(c.state.reply_preview.is_empty());
    assert_eq!(c.drafts.get(7).unwrap().reply_to, 0);
}

fn refreshed(c: &mut Chat, rooms: Value) {
    c.event(Event::Reply {
        method: "get_conversations",
        params: json!({}),
        result: json!({"conversations":rooms}),
    });
}

fn type_in(c: &mut Chat, label: &str, text: &str) {
    let page = &c.state.tools;
    let index = page.rows.iter().position(|r| r.label == label).unwrap();
    c.dispatch(Action::ToolInput {
        generation: page.generation,
        index: index as i32,
        text: text.into(),
    });
}

#[track_caller]
fn shown<'a>(c: &'a Chat, label: &str) -> &'a str {
    let rows = &c.state.tools.rows;
    &rows.iter().find(|r| r.label == label).unwrap().detail
}

#[test]
fn reconnect_restores_typed_text_but_not_passwords_or_old_buttons() {
    let rooms = json!([{"id":7,"kind":"group","nickname":"设计组","speech_role":2,"announcement":"旧公告"}]);
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.online = true;
    refreshed(&mut c, rooms.clone());
    c.set_active(7);
    c.state.messages = vec![
        Message::parse(
            &json!({"id":1,"from":1,"content":"message","text":"原文"}),
            1,
        )
        .unwrap(),
    ];
    type Open = fn(&mut Chat);
    let pages: [(Open, &str); 3] = [
        (|c| assert!(c.dispatch(Action::EditLast)), "消息内容"),
        (
            |c| {
                c.group(7);
                click(c, "编辑群资料");
            },
            "群公告",
        ),
        (|c| assert!(c.dispatch(Action::Attach)), "文件说明（选填）"),
    ];
    for (open, label) in pages {
        open(&mut c);
        let title = c.state.tools.title.clone();
        type_in(&mut c, label, "第一行\n第二行");
        // 断线时即使有页面盖在上面，也只恢复正在编辑的页面。
        c.confirm("确认？", "", |_| panic!("断线前的操作"));
        let old = Action::ToolClick {
            generation: c.state.tools.generation,
            index: 1,
        };
        c.event(Event::Offline);
        c.event(Event::Offline);
        assert!(!c.dispatch(old.clone()));
        c.event(Event::Online(1));
        assert!(c.state.tools.title.is_empty(), "会话权限尚未刷新");
        refreshed(&mut c, rooms.clone());
        assert_eq!(c.state.tools.title, title);
        assert_eq!(shown(&c, label), "第一行\n第二行");
        assert!(!c.dispatch(old));
        c.close_tools();
        refreshed(&mut c, rooms.clone());
        assert!(c.state.tools.title.is_empty(), "关闭后不能再次弹出");
    }

    let mut p = Page::new("资料");
    p.field("昵称", "默认");
    let secret = p.secret("密码");
    c.show_tool(p);
    type_in(&mut c, "昵称", "新昵称");
    type_in(&mut c, "密码", "test-secret");
    c.event(Event::Offline);
    c.event(Event::Online(1));
    refreshed(&mut c, rooms.clone());
    assert_eq!(shown(&c, "昵称"), "新昵称");
    assert!(c.tools.history[0].inputs[secret].is_empty());

    c.event(Event::Offline);
    c.event(Event::LoggedOut(String::new()));
    c.event(Event::Online(2));
    refreshed(&mut c, rooms);
    assert!(c.state.tools.title.is_empty(), "不能带到另一个账号");
}

#[test]
fn restored_message_keeps_its_room_and_accepts_emoji() {
    let rooms = json!([{"id":7,"kind":"group"},{"id":8,"kind":"group"}]);
    let mut c = Chat::default();
    c.state.user = 1;
    c.state.online = true;
    refreshed(&mut c, rooms.clone());
    c.set_active(7);
    assert!(c.dispatch(Action::Tools));
    click(&mut c, "撰写消息");
    type_in(&mut c, "消息内容", "你好");
    click(&mut c, "发起投票");
    type_in(&mut c, "问题（最多 256 个字符）", "哪天？");
    c.event(Event::Offline);
    c.event(Event::Online(1));
    c.set_active(8);
    refreshed(&mut c, rooms.clone());
    assert!(c.state.tools.title.is_empty());
    c.set_active(7);
    refreshed(&mut c, rooms);
    assert_eq!(shown(&c, "问题（最多 256 个字符）"), "哪天？");
    assert!(c.dispatch(Action::ToolBack {
        generation: c.state.tools.generation
    }));
    click(&mut c, "插入表情");
    let category = c.state.tools.rows.last().unwrap().label.clone();
    click(&mut c, &category);
    let emoji = c.state.tools.rows[0].label.clone();
    click(&mut c, &emoji);
    assert_eq!(shown(&c, "消息内容"), format!("你好{emoji}"));
}
