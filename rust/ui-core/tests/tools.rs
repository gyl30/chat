mod tools {
    mod directory;
    mod messages;
    mod settings;
}
use chat_ui_core::{Action, Chat, State, ToolKind, ToolRow};
use std::time::{Duration, Instant};

struct Window(Chat);

impl Window {
    fn account(prefix: &str) -> Self {
        let server = std::env::var("CHAT_TEST_URL").unwrap();
        let mut window = Self(Chat::at(server.clone()));
        assert!(window.0.dispatch(Action::Login {
            server,
            username: format!("{prefix}{}", std::process::id()),
            password: "test-password".into(),
            confirmation: Some("test-password".into()),
        }));
        window.wait(|s| s.online);
        window
    }

    #[track_caller]
    fn wait(&mut self, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        loop {
            self.0.poll();
            let state = self.0.state();
            assert!(
                state.tools.error.is_empty(),
                "操作失败：{}",
                state.tools.error
            );
            if ready(state) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "等待超时，当前页为 {}，提示为 {}",
                state.tools.title,
                state.notice
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn create_channel(&mut self, title: String) -> i64 {
        assert!(self.0.dispatch(Action::Create { title }));
        self.wait(|s| s.owner && s.writable);
        self.0.state().active
    }

    // 分组及群权限通过会话快照同步，页面在打开时读取该快照。
    #[track_caller]
    fn wait_menu_action(&mut self, menu: &[&str], label: &str) {
        let start = Instant::now();
        loop {
            self.path(menu);
            if self.has(label) {
                return;
            }
            self.close();
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "界面未同步「{label}」"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn menu(&mut self, entry: &str) {
        assert!(self.0.dispatch(Action::Tools));
        self.click(entry);
    }

    #[track_caller]
    fn find(&self, predicate: impl Fn(&ToolRow) -> bool) -> i32 {
        let page = &self.0.state().tools;
        page.rows
            .iter()
            .position(predicate)
            .unwrap_or_else(|| panic!("在「{}」中未找到目标行", page.title)) as i32
    }

    fn input(&mut self, label: &str, value: &str) {
        let index = self.find(|r| {
            matches!(r.kind, ToolKind::Field | ToolKind::Text | ToolKind::Secret)
                && r.label.starts_with(label)
        });
        self.0.dispatch(Action::ToolInput {
            generation: self.0.state().tools.generation,
            index,
            text: value.into(),
        });
    }

    #[track_caller]
    fn path(&mut self, path: &[&str]) {
        self.0.poll();
        if self.0.state().tools.title.is_empty() {
            assert!(self.0.dispatch(Action::Tools));
        }
        for label in path {
            self.click(label);
        }
    }

    #[track_caller]
    fn click(&mut self, label: &str) {
        let index = self
            .find(|r| matches!(r.kind, ToolKind::Button | ToolKind::Danger) && r.label == label);
        self.choose(index);
    }

    #[track_caller]
    fn choose(&mut self, index: i32) {
        let generation = self.0.state().tools.generation;
        assert!(self.0.dispatch(Action::ToolClick { generation, index }));
        self.wait(|s| !s.tools.busy && s.tools.generation != generation);
    }

    fn hit(&mut self, snippet: &str) {
        let index = self.find(|r| r.kind == ToolKind::Button && r.detail.contains(snippet));
        self.choose(index);
        assert_eq!(self.0.state().tools.title, "消息详情");
    }

    fn close(&mut self) {
        let generation = self.0.state().tools.generation;
        assert!(self.0.dispatch(Action::ToolClose { generation }));
    }

    fn has(&self, label: &str) -> bool {
        self.0.state().tools.rows.iter().any(|r| r.label == label)
    }
}
