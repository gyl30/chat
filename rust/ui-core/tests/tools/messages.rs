use crate::*;

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn message_edits_search_bookmarks_and_retraction() {
    let mut owner = Window::account("editor");
    owner.create_channel(format!("记录 {}", std::process::id()));
    owner.menu("撰写消息");
    owner.input("消息内容", "**初稿**");
    owner.click("发送 Markdown");
    owner.wait(|s| s.messages.iter().any(|m| m.body.contains("初稿")));
    owner.menu("消息操作");
    owner.hit("初稿");
    owner.click("编辑消息");
    owner.input("消息内容", "**定稿**");
    owner.click("保存");
    owner.wait(|s| s.messages.iter().any(|m| m.body.contains("定稿")));
    owner.menu("搜索消息");
    owner.input("关键词", "定稿");
    owner.click("搜索当前会话");
    owner.hit("定稿");
    owner.click("收藏消息");
    owner.menu("我的收藏");
    owner.input("收藏关键词", "定稿");
    owner.click("搜索收藏");
    owner.hit("定稿");
    assert!(owner.has("取消收藏"));
    owner.click("回复");
    owner.input("消息内容", "确认收到");
    owner.click("发送");
    owner.wait(|s| s.messages.len() == 2);
    owner.menu("搜索消息");
    owner.input("关键词", "确认收到");
    owner.click("搜索全部会话");
    owner.hit("确认收到");
    let quoted =
        owner.find(|r| r.label.starts_with("查看被回复的消息") && r.detail.contains("定稿"));
    owner.choose(quoted);
    owner.click("撤回消息");
    assert!(owner.has("确认"));
    owner.click("确认");
    owner.wait(|s| s.messages.iter().any(|m| m.body == "消息已撤回"));
    owner.menu("我的收藏");
    assert!(owner.has("原消息已不可用"));
    owner.click("取消收藏");
    owner.menu("我的收藏");
    assert!(owner.has("暂无结果"));
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn subscribers_can_vote_but_cannot_publish_or_end_polls() {
    let mut owner = Window::account("pollowner");
    let mut reader = Window::account("pollreader");
    let title = format!("投票 {}", std::process::id());
    let id = owner.create_channel(title.clone());
    owner.menu("撰写消息");
    owner.click("发起投票");
    owner.input("问题", "选择日期");
    owner.input("选项 1", "周六");
    owner.input("选项 2", "周日");
    owner.click("实名多选");
    owner.wait(|s| s.messages.iter().any(|m| m.body.contains("选择日期")));
    assert!(reader.0.dispatch(Action::Discover { query: title }));
    reader.wait(|s| s.channels.iter().any(|v| v.id == id));
    assert!(reader.0.dispatch(Action::Subscribe { id }));
    reader.wait(|s| s.active == id && s.channel && !s.messages.is_empty() && !s.writable);
    assert!(reader.0.dispatch(Action::Tools));
    assert!(!reader.has("撰写消息"));
    assert!(!reader.0.dispatch(Action::Send {
        text: "禁止发布".into()
    }));
    reader.click("消息操作");
    reader.hit("选择日期");
    for label in ["回复", "编辑消息", "撤回消息", "表情回应"] {
        assert!(!reader.has(label));
    }
    owner.menu("消息操作");
    owner.hit("选择日期");
    owner.click("表情回应");
    owner.click("👍  赞");
    reader.wait(|s| {
        s.tools
            .rows
            .iter()
            .any(|r| r.label == "表情回应" && r.detail == "👍 1")
    });
    assert!(reader.0.state().messages[0].activity.contains("👍 1"));
    reader.click("投票与结果");
    assert!(!reader.has("结束投票"));
    reader.click("1. 周六");
    owner.menu("消息操作");
    owner.hit("选择日期");
    owner.click("投票与结果");
    owner.click("2. 周日");
    owner.click("提交投票");
    reader.wait(|s| s.tools.rows.iter().any(|r| r.detail.contains("1 人参与")));
    assert!(reader.has("✓ 1. 周六"));
    assert!(
        reader.0.state().messages[0]
            .stamp()
            .starts_with("投票 · 1 人参与　👍 1")
    );
    reader.click("2. 周日");
    reader.click("提交投票");
    assert!(reader.has("撤回投票"));
    assert!(reader.has("查看选项 2 的投票人"));
    reader.click("查看选项 1 的投票人");
    assert!(reader.has(&reader.0.state().username));
    owner.wait(|s| s.tools.rows.iter().any(|r| r.detail.contains("2 人参与")));
    owner.click("1. 周六");
    owner.click("提交投票");
    let name = &owner.0.state().username;
    reader.wait(|s| s.tools.rows.iter().any(|r| &r.label == name));
    assert!(reader.0.dispatch(Action::ToolBack {
        generation: reader.0.state().tools.generation
    }));
    owner.click("结束投票");
    owner.click("确认");
    reader.wait(|s| s.tools.rows.iter().any(|r| r.detail.contains("已结束")));
    assert!(!reader.has("撤回投票"));
    assert!(!reader.has("提交投票"));
    assert!(
        reader.0.state().messages[0]
            .activity
            .starts_with("已结束 · 2 人参与")
    );
    assert!(
        reader
            .0
            .state()
            .tools
            .rows
            .iter()
            .any(|r| r.detail.contains("已结束"))
    );
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn paged_history_search_reactions_and_forwarded_messages() {
    let mut owner = Window::account("history");
    owner.create_channel(format!("历史记录 {}", std::process::id()));
    for index in 1..=52 {
        assert!(owner.0.dispatch(Action::Send {
            text: format!("记录第{index}条")
        }));
    }
    owner.wait(|s| s.messages.len() == 52);
    owner.menu("消息操作");
    owner.click("更早的消息");
    owner.hit("记录第1条");
    owner.click("表情回应");
    owner.click("👍  赞");
    owner.menu("搜索消息");
    owner.input("关键词", "记录第");
    owner.click("搜索全部会话");
    owner.click("下一页");
    owner.hit("记录第1条");
    assert!(
        owner
            .0
            .state()
            .tools
            .rows
            .iter()
            .any(|row| row.label == "表情回应" && row.detail.contains("👍 1"))
    );
    owner.close();

    owner.menu("消息操作");
    owner.click("多选消息");
    owner.input("本页消息序号", "2，1");
    owner.click("合并转发");
    let title = owner.0.state().title.clone();
    owner.click(&title);
    owner.wait(|s| s.messages.len() == 53);
    owner.menu("消息操作");
    owner.hit("聊天记录");
    owner.click("查看聊天记录");
    let contents: Vec<_> = owner
        .0
        .state()
        .tools
        .rows
        .iter()
        .map(|r| r.detail.as_str())
        .collect();
    assert_eq!(contents, ["记录第51条", "记录第52条"]);
    owner.close();
    owner.menu("消息操作");
    owner.click("多选消息");
    owner.input("本页消息序号", "2 3");
    owner.click("撤回所选消息");
    owner.click("确认");
    owner.wait(|s| s.messages.iter().filter(|m| m.body == "消息已撤回").count() == 2);
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn concurrent_edits_require_confirmation_for_each_new_version() {
    let mut first = Window::account("edits");
    let id = first.create_channel(format!("改稿 {}", std::process::id()));
    assert!(first.0.dispatch(Action::Send {
        text: "原稿".into()
    }));
    first.wait(|s| s.messages.len() == 1);
    let server = std::env::var("CHAT_TEST_URL").unwrap();
    let mut other = Window(Chat::at(server.clone()));
    assert!(other.0.dispatch(Action::Login {
        server,
        username: first.0.state().username.clone(),
        password: "test-password".into(),
        confirmation: None,
    }));
    other.wait(|s| s.online && s.rooms.iter().any(|r| r.id == id));
    assert!(other.0.dispatch(Action::Open { id }));
    other.wait(|s| s.messages.len() == 1);
    assert!(first.0.dispatch(Action::EditLast));
    first.input("消息内容", "本地改稿");
    for (button, body) in [("保存", "远端一稿"), ("继续保存", "远端二稿")] {
        assert!(other.0.dispatch(Action::EditLast));
        other.input("消息内容", body);
        other.click("保存");
        first.wait(|s| s.messages[0].body == body);
        first.click(button);
        assert_eq!(first.0.state().tools.title, "确认覆盖消息");
        assert_eq!(first.0.state().messages[0].body, body);
    }
    first.click("继续保存");
    other.wait(|s| s.messages[0].body == "本地改稿");
}
