use crate::*;

impl Window {
    fn name(&self) -> String {
        format!("@{}", self.0.state().username)
    }

    fn request(&mut self, other: &Self) {
        self.path(&["联系人"]);
        self.input("用户名、昵称或好友备注", &other.0.state().username);
        self.path(&["添加好友", &other.name(), "添加好友"]);
        assert!(self.0.state().tools.title.is_empty());
    }

    fn accept(&mut self, other: &Self) {
        self.path(&["联系人", "好友申请", &other.name(), "接受好友申请"]);
        assert!(self.0.state().tools.title.is_empty());
    }

    fn join(&mut self, token: &str) {
        self.path(&["群聊"]);
        self.input("群邀请码", token);
        self.path(&["加入群聊"]);
    }
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn friendship_requests_directory_and_contact_actions() {
    let mut alice = Window::account("diralice");
    let mut bob = Window::account("dirbob");
    alice.request(&bob);
    alice.path(&["联系人", "好友申请", &bob.name()]);
    assert!(alice.has("已发送好友申请"));
    assert!(!alice.has("接受好友申请"));
    alice.close();
    bob.path(&["联系人", "好友申请", &alice.name(), "拒绝好友申请", "确认"]);
    alice.request(&bob);
    bob.accept(&alice);

    alice.path(&["联系人", "好友分组"]);
    alice.input("新分组名称（最多 32 个字符）", "同事");
    alice.path(&["新建分组"]);
    alice.path(&["联系人", &bob.name(), "移动到分组", "同事"]);
    alice.path(&["联系人", "好友分组", "同事"]);
    alice.input("分组名称", "项目组");
    alice.path(&["重命名分组"]);
    alice.path(&["联系人"]);
    assert!(alice.has("项目组"));
    alice.path(&[&bob.name()]);
    alice.input("好友备注", "同桌");
    alice.path(&["保存备注"]);
    let contact = format!("同桌 · {}", bob.name());
    alice.path(&["联系人"]);
    alice.input("用户名、昵称或好友备注", "同桌");
    alice.path(&["搜索好友", &contact, "发消息"]);
    alice.wait(|s| s.active > 0 && s.writable);
    let direct = alice.0.state().active;
    assert!(alice.0.dispatch(Action::Edit {
        id: direct,
        text: "保留草稿".into()
    }));
    alice.path(&["查看名片", "拉黑", "确认"]);
    alice.wait(|s| s.active == direct && !s.writable);
    assert!(alice.0.state().read_only_hint.contains("拉黑"));
    assert!(!alice.0.dispatch(Action::Send {
        text: "不应发出".into()
    }));
    alice.path(&["联系人", "黑名单", &bob.name()]);
    assert!(!alice.has("发消息"));
    alice.path(&["取消拉黑"]);
    alice.wait(|s| s.active == direct && s.writable);
    assert_eq!(alice.0.state().draft, "保留草稿");
    alice.path(&["联系人", "好友分组", "项目组", "删除分组", "确认"]);
    alice.path(&["联系人"]);
    assert!(alice.has("我的好友"));
    alice.path(&[&contact, "删除好友", "确认"]);
    bob.path(&["联系人"]);
    assert!(!bob.has(&alice.name()));
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn group_invitation_approval_permissions_and_transfer() {
    let mut owner = Window::account("teamowner");
    let mut member = Window::account("teammember");
    let mut guest = Window::account("teamguest");
    owner.request(&member);
    member.accept(&owner);
    owner.path(&["群聊", "创建群聊", &member.name(), "下一步"]);
    owner.input("群聊名称", "讨论群");
    owner.path(&["创建群聊"]);
    owner.wait(|s| s.active > 0 && s.writable);
    let group = owner.0.state().active;
    member.wait(|s| s.rooms.iter().any(|r| r.id == group));
    assert!(member.0.dispatch(Action::Open { id: group }));
    member.path(&["群管理"]);
    assert!(!member.has("群邀请码") && !member.has("解散群聊") && !member.has("邀请好友"));
    member.close();
    owner.path(&["群管理", "编辑群资料"]);
    owner.input("群公告", "下周例会");
    owner.path(&["更新群公告"]);
    owner.path(&["群管理", "开启入群审批"]);
    owner.path(&["群管理", "群邀请码", "生成邀请码"]);
    let token = owner
        .0
        .state()
        .tools
        .rows
        .iter()
        .find(|r| r.kind == ToolKind::Field)
        .unwrap()
        .detail
        .clone();
    owner.close();
    guest.join(&token.to_ascii_lowercase());
    assert_eq!(guest.0.state().active, 0);
    owner.path(&["群管理", "入群申请", &guest.name(), "拒绝入群", "确认"]);
    guest.join(&token);
    owner.path(&["群管理", "入群申请", &guest.name(), "同意入群"]);
    guest.wait(|s| s.rooms.iter().any(|r| r.id == group));
    assert!(guest.0.dispatch(Action::Open { id: group }));
    guest.path(&["群管理"]);
    assert!(guest.has("群公告"));
    guest.close();
    owner.path(&["群管理", "群邀请码", "撤销邀请码", "确认"]);
    owner.path(&["群管理", "群成员", &member.name()]);
    assert!(!owner.has("转让群主"));
    owner.path(&["设为管理员"]);
    owner.path(&["群管理", "全员禁言"]);
    guest.wait(|s| !s.writable);
    assert!(!guest.0.dispatch(Action::Send {
        text: "不可发送".into()
    }));
    member.wait(|s| {
        s.rooms
            .iter()
            .any(|r| r.id == group && r.subtitle == "3 位成员")
    });
    member.path(&["群管理", "群成员", &guest.name()]);
    assert!(member.has("成员禁言") && !member.has("设为管理员"));
    member.path(&["成员禁言", "10 分钟"]);
    owner.wait_menu_action(&["群管理"], "解除全员禁言");
    owner.path(&["解除全员禁言"]);
    member.path(&["群管理", "群成员", &guest.name(), "成员禁言", "解除禁言"]);
    guest.wait(|s| s.writable);
    member.path(&["群管理", "群成员", &guest.name(), "移出群聊", "确认"]);
    guest.wait(|s| s.active == 0);
    owner.request(&guest);
    guest.accept(&owner);
    owner.path(&["群管理", "邀请好友", &guest.name(), "邀请入群"]);
    guest.wait(|s| s.rooms.iter().any(|r| r.id == group));
    assert!(guest.0.dispatch(Action::Open { id: group }));
    guest.path(&["群管理", "退出群聊", "确认"]);
    guest.wait(|s| s.active == 0);
    owner.path(&["群管理", "群成员", &member.name()]);
    assert!(!owner.has("成员禁言"));
    owner.path(&["转让群主", "确认"]);
    member.wait_menu_action(&["群管理"], "解散群聊");
    member.path(&["解散群聊", "确认"]);
    owner.wait(|s| s.active == 0 && s.rooms.iter().all(|r| r.id != group));
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn pinned_bar_tracks_the_group_and_rechecks_permissions() {
    let mut owner = Window::account("pinowner");
    let mut member = Window::account("pinmember");
    owner.request(&member);
    member.accept(&owner);
    owner.path(&["群聊", "创建群聊", &member.name(), "下一步"]);
    owner.input("群聊名称", "置顶测试");
    owner.click("创建群聊");
    owner.wait(|s| s.active > 0 && s.writable);
    let id = owner.0.state().active;
    member.wait(|s| s.rooms.iter().any(|r| r.id == id));
    assert!(member.0.dispatch(Action::Open { id }));
    assert!(owner.0.dispatch(Action::Send {
        text: "今天\n  开会".into()
    }));
    owner.wait(|s| s.messages.len() == 1);
    let message = owner.0.state().messages[0].id;
    owner.menu("消息操作");
    owner.hit("今天");
    owner.click("置顶消息");
    owner.wait(|s| s.pin.as_ref().is_some_and(|p| p.can_unpin));
    member.wait(|s| s.pin.is_some());
    let pin = member.0.state().pin.as_ref().unwrap();
    assert_eq!(
        pin.summary,
        format!("置顶消息 · {}：今天 开会", owner.0.state().username)
    );
    assert!(!pin.can_unpin);
    assert!(!member.0.dispatch(Action::Unpin { message }));
    assert!(member.0.dispatch(Action::Locate { id, message }));
    member.wait(|s| s.anchor == message);
    assert!(!owner.0.dispatch(Action::Unpin {
        message: message + 1
    }));
    assert!(owner.0.dispatch(Action::Unpin { message }));
    for window in [&mut owner, &mut member] {
        window.wait(|s| s.active == id && s.pin.is_none());
    }
}
