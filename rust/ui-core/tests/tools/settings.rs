use crate::*;

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn credentials_and_profile_stay_scoped_to_the_current_login() {
    let mut w = Window::account("settings");
    w.path(&["账号设置", "个人资料"]);
    w.input("昵称", "星河");
    w.input("个性签名", "桌面端测试");
    w.click("保存资料");
    w.path(&["账号设置", "个人资料"]);
    assert!(w.0.state().tools.rows.iter().any(|r| r.detail == "星河"));
    w.close();
    w.path(&["账号设置", "登录设备"]);
    assert!(
        w.0.state()
            .tools
            .rows
            .iter()
            .any(|r| r.label.starts_with("当前设备"))
    );
    w.close();
    w.path(&["账号设置", "修改密码"]);
    w.input("当前密码", "test-password");
    w.input("新密码", "new-password");
    w.input("确认新密码", "new-password");
    let public = serde_json::to_string(w.0.state()).unwrap();
    assert!(!public.contains("test-password") && !public.contains("new-password"));
    w.click("修改密码");
    w.path(&["账号设置", "注销账号"]);
    w.input("输入当前密码", "new-password");
    w.click("永久注销");
    w.wait(|s| s.user == 0 && !s.online && s.notice.contains("已注销"));
    assert!(w.0.state().tools.rows.is_empty());
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn drafts_folders_and_history_round_trip() {
    let mut w = Window::account("folders");
    let room = w.create_channel("随记".into());
    w.path(&["会话分组", "新建会话分组"]);
    w.input("分组名称", "常用");
    w.click("保存");
    w.wait_menu_action(&["会话分组"], "常用");
    w.path(&["常用", "将当前会话移入此分组"]);
    let title = w.0.state().title.clone();
    w.wait_menu_action(&["会话分组", "常用"], &title);
    w.path(&["删除分组", "确认"]);
    w.path(&["会话设置", "置顶会话"]);
    w.wait_menu_action(&["会话设置"], "取消置顶");
    w.path(&["消息通知", "永久免打扰"]);
    assert!(w.0.dispatch(Action::Send {
        text: "保留草稿".into()
    }));
    w.wait(|s| !s.messages.is_empty());
    assert!(w.0.dispatch(Action::Edit {
        id: room,
        text: "未发送".into()
    }));
    w.path(&["会话设置", "清空聊天记录", "确认"]);
    w.wait(|s| s.messages.is_empty() && s.draft == "未发送");
    w.path(&[
        "草稿与发件箱",
        &format!("草稿 · {title}"),
        "删除草稿",
        "确认",
    ]);
    w.wait(|s| s.draft.is_empty());
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn login_devices_follow_other_sessions_without_reopening_closed_pages() {
    let mut first = Window::account("devices");
    first.path(&["账号设置", "登录设备"]);
    assert!(first.has("其他设备"));

    let server = std::env::var("CHAT_TEST_URL").unwrap();
    let mut second = Window(Chat::at(server.clone()));
    assert!(second.0.dispatch(Action::Login {
        server,
        username: first.0.state().username.clone(),
        password: "test-password".into(),
        confirmation: None,
    }));
    second.wait(|s| s.online);
    first.wait(|s| !s.tools.busy && s.tools.rows.iter().any(|r| r.label == "退出其他设备"));
    first.click("退出其他设备");
    let generation = first.0.state().tools.generation;
    assert!(second.0.dispatch(Action::Logout));
    second.wait(|s| !s.online);
    first.0.poll();
    assert_eq!(first.0.state().tools.title, "退出所有其他设备？");
    assert!(first.0.dispatch(Action::ToolBack { generation }));
    first.wait(|s| !s.tools.busy && s.tools.rows.iter().any(|r| r.label == "其他设备"));
    assert!(!first.has("退出其他设备"));
    assert!(first.0.dispatch(Action::ToolBack {
        generation: first.0.state().tools.generation
    }));
    assert_eq!(first.0.state().tools.title, "账号与安全");

    let index = first.find(|row| row.label == "登录设备");
    assert!(first.0.dispatch(Action::ToolClick {
        generation: first.0.state().tools.generation,
        index,
    }));
    first.close();
    first.path(&["账号设置", "个人资料"]);
    assert_eq!(first.0.state().tools.title, "个人资料");
}
