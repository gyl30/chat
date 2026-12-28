use super::*;
use std::{cell::RefCell, rc::Rc, time::Instant};

/// 在真实窗口中驱动界面，会话状态来自 CHAT_TEST_URL 指向的服务。
struct Driver {
    window: gpui::WindowHandle<Root>,
    desktop: Entity<Desktop>,
    cx: gpui::AsyncApp,
}

impl Driver {
    fn step<R>(
        &mut self,
        run: impl FnOnce(&mut Desktop, &mut Window, &mut Context<Desktop>) -> R,
    ) -> R {
        let desktop = self.desktop.clone();
        self.window
            .update(&mut self.cx, |_, window, cx| {
                desktop.update(cx, |desktop, cx| run(desktop, window, cx))
            })
            .unwrap()
    }

    fn act(&mut self, action: Action) {
        self.step(|desktop, window, cx| desktop.update_chat(Some(action), window, cx));
    }

    async fn wait(&mut self, ready: impl Fn(&chat_ui_core::State) -> bool) {
        let start = Instant::now();
        while !self.step(|desktop, _, _| ready(desktop.chat.state())) {
            assert!(start.elapsed() < Duration::from_secs(12), "等待超时");
            self.cx
                .background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }
    }

    /// 在当前光标处输入，返回会话保存的草稿。
    fn type_text(&mut self, text: &'static str) -> String {
        self.step(|desktop, window, cx| {
            desktop
                .draft
                .update(cx, |input, cx| input.insert(text, window, cx));
        });
        self.step(|desktop, _, _| desktop.chat.state().draft.clone())
    }

    async fn create_channel(&mut self, title: &str) -> i64 {
        let previous = self.step(|desktop, _, _| desktop.chat.state().active);
        self.act(Action::Create {
            title: title.into(),
        });
        self.wait(|s| s.writable && s.active != previous).await;
        self.step(|desktop, _, _| desktop.chat.state().active)
    }
}

async fn restored_draft(driver: &mut Driver) -> String {
    let server = std::env::var("CHAT_TEST_URL").unwrap();
    driver.step(|desktop, _, _| desktop.chat = Chat::at(server.clone()));
    driver.act(Action::Login {
        server,
        username: format!("gpui{}", std::process::id()),
        password: "test-password".into(),
        confirmation: Some("test-password".into()),
    });
    driver.wait(|s| s.online).await;
    let first = driver.create_channel("第一个频道").await;
    let second = driver.create_channel("第二个频道").await;
    driver.act(Action::Open { id: first });
    driver.wait(|s| s.active == first && s.writable).await;
    driver.type_text("第一行\n草稿");
    driver.act(Action::Open { id: second });
    driver.wait(|s| s.active == second).await;
    driver.act(Action::Open { id: first });
    driver.wait(|s| s.active == first && s.writable).await;
    driver.type_text("续写")
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务，并在独立 Xvfb 中运行"]
fn typing_after_switching_conversations_continues_the_draft() {
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let view = Rc::new(RefCell::new(None));
            let slot = view.clone();
            let opening = cx.open_window(WindowOptions::default(), move |window, cx| {
                let desktop = cx.new(|cx| Desktop::new(window, cx));
                *slot.borrow_mut() = Some(desktop.clone());
                cx.new(|cx| Root::new(desktop, window, cx))
            });
            cx.spawn(async move |cx| {
                let window = opening.await.unwrap();
                let desktop = view.borrow_mut().take().unwrap();
                let mut driver = Driver {
                    window,
                    desktop,
                    cx: cx.clone(),
                };
                *output.borrow_mut() = Some(restored_draft(&mut driver).await);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    assert_eq!(result.take().as_deref(), Some("第一行\n草稿续写"));
}
