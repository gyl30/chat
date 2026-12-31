pub(super) mod people;

use super::*;
use crate::view::*;
use iced::{
    Center, Fill,
    widget::{container, row, space},
};

impl App {
    pub fn panel_view(&self, panel: &Panel) -> (Ui<'_>, iced::Size, crate::kit::Side) {
        match *panel {
            Panel::Emoji(tab) => self.emoji_panel(tab),
        }
    }

    pub fn dialog_view<'a>(&'a self, dialog: &'a Dialog) -> Ui<'a> {
        let view = self
            .people_view(dialog)
            .or_else(|| self.account_view(dialog))
            .or_else(|| self.record_view(dialog));
        view.unwrap_or_else(|| match dialog {
            &Dialog::Readers(message) => self.readers_dialog(message),
            Dialog::Confirm(confirm) => self.confirm_view(confirm),
            Dialog::Prompt(prompt) => self.prompt_view(prompt),
            Dialog::EditMessage(_) => self.edit_dialog(),
            _ => self.viewer_dialog(),
        })
    }
}
