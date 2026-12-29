mod appearance;
mod scale;
mod view;

use appearance::Appearance;
use chat_ui_core::theme::Preference;

use chat_ui_core::{Action, Chat};
use relm4::{
    Component, ComponentParts, ComponentSender, RelmApp,
    gtk::{self, glib, prelude::*},
};
use std::time::Duration;
use view::View;

fn main() {
    let app = RelmApp::new("io.github.gyl30.ChatGtk").with_args(vec![]);
    app.allow_multiple_instances(true);
    app.run::<Desktop>(());
}

struct Desktop {
    chat: Chat,
    appearance: Appearance,
}

#[derive(Clone, Debug)]
enum Event {
    Poll,
    SystemTheme,
    Theme(Preference),
    Login,
    ToggleRegistration,
    Logout,
    Dismiss,
    Refresh,
    Tools,
    ToolBack(i32),
    ToolClose(i32),
    ToolClick { generation: i32, index: i32 },
    ToolInput { generation: i32, index: i32 },
    ToolStroke(i32, Vec<[f32; 2]>),
    ToolZoom { generation: i32, zoom_in: bool },
    FilterRooms,
    Open(i64),
    Sidebar(String),
    SearchKey(String),
    Escape,
    EditLast,
    MoveRoom { id: i64, target: String },
    Markdown,
    Emoji,
    Mention,
    Attach,
    Capture,
    PastePicture,
    Search,
    ReviewLink { id: i64, index: usize },
    OpenPicture(i64),
    Adjacent { previous: bool },
    History,
    SelectionMenu,
    MessageMenu(i64),
    QuickReply(i64),
    CancelReply,
    SelectMessage(i64, bool),
    Newer,
    Latest,
    GoBack,
    Locate(i64, i64),
    Unpin(i64),
    Edited,
    Send,
    Discover,
    Back,
    MoreChannels,
    Create,
    Subscribe(i64),
    ConfirmLeave,
    Leave { id: i64, owner: bool },
}

impl Component for Desktop {
    type Init = ();
    type Input = Event;
    type Output = ();
    type CommandOutput = ();
    type Root = gtk::ApplicationWindow;
    type Widgets = View;

    fn init_root() -> Self::Root {
        let scale = chat_ui_core::UiScale::factor();
        gtk::ApplicationWindow::builder()
            .title("Chat · GTK4")
            .default_width((1080. * scale) as i32)
            .default_height((740. * scale) as i32)
            .build()
    }

    fn init(_: (), root: Self::Root, sender: ComponentSender<Self>) -> ComponentParts<Self> {
        let appearance = Appearance::new(sender.input_sender().clone());
        let title = appearance.apply();
        let model = Self {
            chat: Chat::new(),
            appearance,
        };
        let policy = model.chat.close_policy();
        root.connect_close_request(move |win| {
            if policy.hide_on_close() {
                win.hide();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        if let Some(settings) = gtk::Settings::default() {
            let notify = sender.input_sender().clone();
            settings.connect_gtk_theme_name_notify(move |_| {
                let _ = notify.send(Event::SystemTheme);
            });
            let notify = sender.input_sender().clone();
            settings.connect_gtk_application_prefer_dark_theme_notify(move |_| {
                let _ = notify.send(Event::SystemTheme);
            });
        }
        let events = sender.input_sender().clone();
        let widgets = View::new(
            &root,
            model.chat.state(),
            &events,
            model.appearance.selector(),
            title,
        );
        glib::timeout_add_local(Duration::from_millis(130), move || {
            if events.send(Event::Poll).is_ok() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        view: &mut View,
        event: Event,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        // 即使轮询或切换事件排在输入信号前，也先保存屏幕上的最新文字。
        if let Some(edit) = view.conversation.take_edit() {
            self.chat.dispatch(edit);
        }
        let state = self.chat.state();
        let action = match event {
            Event::SystemTheme => return view.set_title_bar(self.appearance.apply()),
            Event::Theme(mode) => return view.set_title_bar(self.appearance.switch(mode)),
            Event::Edited => return,
            Event::Poll => {
                if let Some((viewport, seen)) = view.reading(root) {
                    self.chat.dispatch(viewport);
                    if let Some(seen) = seen {
                        self.chat.dispatch(seen);
                    }
                }
                let changed = self.chat.poll();
                match self.chat.window_action() {
                    Some(chat_ui_core::WindowAction::Show(token)) => {
                        root.unminimize();
                        if let Some(token) = token {
                            root.set_startup_id(token.as_str());
                        }
                        root.present();
                    }
                    Some(chat_ui_core::WindowAction::Quit) => root.close(),
                    None => {}
                }
                if !changed {
                    return;
                }
                view.render(&self.chat, sender.input_sender());
                return;
            }
            Event::ToggleRegistration => {
                view.login.toggle_registration();
                Action::Dismiss
            }
            Event::Login => view.login.action(),
            Event::Logout => Action::Logout,
            Event::Dismiss => Action::Dismiss,
            Event::Refresh => Action::Refresh,
            Event::Tools => Action::Tools,
            Event::ToolBack(generation) => Action::ToolBack { generation },
            Event::ToolClose(generation) => Action::ToolClose { generation },
            Event::ToolClick { generation, index } => Action::ToolClick { generation, index },
            Event::ToolZoom {
                generation,
                zoom_in,
            } => Action::ToolZoom {
                generation,
                zoom_in,
            },
            Event::ToolStroke(generation, points) => {
                if self
                    .chat
                    .dispatch(Action::ToolStroke { generation, points })
                {
                    view.render(&self.chat, sender.input_sender());
                }
                return;
            }
            Event::ToolInput { generation, index } => {
                if let Some(text) = view.tools.input(generation, index) {
                    self.chat.dispatch(Action::ToolInput {
                        generation,
                        index,
                        text,
                    });
                }
                return;
            }
            Event::FilterRooms => Action::FilterRooms {
                query: view.room_search.text().into(),
            },
            Event::History => Action::History,
            Event::SelectionMenu => Action::SelectionMenu,
            Event::MessageMenu(message) => Action::MessageMenu { message },
            Event::QuickReply(message) => Action::QuickReply { message },
            Event::CancelReply => Action::ReplyTo { message: 0 },
            Event::SelectMessage(message, extend) => Action::SelectMessage { message, extend },
            Event::Newer => Action::Newer,
            Event::Latest => Action::Latest,
            Event::GoBack => Action::GoBack,
            Event::Unpin(message) => Action::Unpin { message },
            Event::Locate(id, message) => Action::Locate { id, message },
            Event::MoveRoom { id, ref target } => {
                let Some(folder) = self.chat.state().drop_folder(target) else {
                    return;
                };
                Action::MoveRoom { id, folder }
            }
            Event::Markdown => Action::Markdown,
            Event::Emoji => view.conversation.picker(Action::Emoji),
            Event::Mention => view.conversation.picker(Action::Mention),
            Event::Attach => Action::Attach,
            Event::Capture => Action::Capture,
            Event::PastePicture => Action::PastePicture,
            Event::Search => Action::Search,
            Event::ReviewLink { id, index } => Action::ReviewLink { id, index },
            Event::OpenPicture(message) => Action::OpenPicture { message },
            Event::Sidebar(ref key) => Action::Sidebar { key: key.clone() },
            Event::SearchKey(ref key) => Action::SearchKey { key: key.clone() },
            Event::Escape => Action::Escape,
            Event::EditLast => Action::EditLast,
            Event::Open(id) => Action::Open { id },
            Event::Adjacent { previous } => Action::Adjacent { previous },
            Event::Send => Action::Send {
                text: view.conversation.text(),
            },
            Event::Back => {
                view.show_conversation();
                return;
            }
            Event::Discover => {
                view.show_channels();
                Action::Discover {
                    query: view.channels.query.text().into(),
                }
            }
            Event::MoreChannels => Action::MoreChannels,
            Event::Create => Action::Create {
                title: view.channels.title.text().into(),
            },
            Event::Subscribe(id) => Action::Subscribe { id },
            Event::ConfirmLeave => {
                view::confirm_leave(root, state, sender.input_sender());
                return;
            }
            Event::Leave { id, owner } => {
                if state.active != id || state.owner != owner {
                    return;
                }
                if owner {
                    Action::DeleteChannel
                } else {
                    Action::Unsubscribe
                }
            }
        };
        if self.chat.dispatch(action) {
            match event {
                Event::Login => GtkWindowExt::set_focus(root, None::<&gtk::Widget>),
                Event::Create => view.channels.title.set_text(""),
                Event::Open(_) | Event::Sidebar(_) => view.show_conversation(),
                Event::QuickReply(_) | Event::CancelReply => view.conversation.focus_input(),
                _ => {}
            }
        }
        view.render(&self.chat, sender.input_sender());
        if matches!(event, Event::Escape) && self.chat.state().active == 0 {
            view.room_search.grab_focus();
        }
    }
}
