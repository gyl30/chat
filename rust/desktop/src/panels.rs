pub(super) mod people;
mod settings;

use super::*;
use crate::view::*;
use iced::{
    Center, Fill,
    widget::{column, container, row, space, text},
};

fn card<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    container(content)
        .padding(16)
        .width(Fill)
        .style(|theme| panel(surface(theme), 12.))
        .into()
}

impl App {
    pub fn panel_view(&self, panel: &Panel) -> (Ui<'_>, iced::Size, crate::kit::Side) {
        match *panel {
            Panel::Emoji(tab) => self.emoji_panel(tab),
        }
    }

    pub fn dialog_view<'a>(&'a self, dialog: &'a Dialog) -> Ui<'a> {
        if let Some(view) = self.people_view(dialog) {
            return view;
        }
        if let Some(view) = self.record_view(dialog) {
            return view;
        }
        let (title, body) = match dialog {
            &Dialog::Readers(message) => return self.readers_dialog(message),
            Dialog::Confirm(confirm) => return self.confirm_view(confirm),
            Dialog::Prompt(prompt) => return self.prompt_view(prompt),
            Dialog::Preview => return self.viewer_dialog(),
            Dialog::EditMessage(_) => return self.edit_dialog(),
            Dialog::Settings => ("个人设置", self.settings()),
            _ => ("", column![].into()),
        };
        let body = self
            .kit()
            .scroll(container(body).width(Fill).padding([0, 10]))
            .id("panels")
            .height(Fill);
        self.kit()
            .list_dialog(title, self.list_height(), body, Vec::new())
    }
}
