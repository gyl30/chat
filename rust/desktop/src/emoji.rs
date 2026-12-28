use super::*;
use crate::view::*;
use iced::widget::{button, column, container, row, scrollable, text, tooltip};

use chat_ui_media::emoji::CATEGORIES;
pub use chat_ui_media::emoji::{Recent, Tab};

impl App {
    pub fn insert_emoji(&mut self, value: &'static str) -> Task<Action> {
        use iced::widget::text_editor::{Action as EditAction, Edit};
        if !matches!(self.timeline.menu, Menu::Emoji(_)) {
            return Task::none();
        }
        self.timeline.menu = Menu::Closed;
        self.edit(EditAction::Edit(Edit::Paste(std::sync::Arc::new(
            value.into(),
        ))));
        self.recent_emoji.remember(value);
        if let Err(error) = self.recent_emoji.save() {
            self.info = format!("无法保存最近使用的表情：{error}");
        }
        operation::focus("compose")
    }

    pub fn emoji_picker(&self, tab: Tab) -> Ui<'_> {
        let metrics = &self.skin().metrics;
        let m = &metrics.emoji;
        let side = f32::from(m.button);
        let spacing = f32::from(m.grid_spacing);
        let glyph = |value: &'static str, size: u8, height| {
            button(
                container(
                    text(value)
                        .font(iced::Font::with_name(&metrics.font.emoji_family))
                        .size(f32::from(size))
                        .shaping(text::Shaping::Advanced),
                )
                .center_x(side)
                .center_y(height),
            )
            .padding(0)
            .style(button::text)
        };
        let category = |icon, label: &'static str, target| {
            let mut key = glyph(icon, metrics.font.large, f32::from(m.tab_height));
            if target == tab {
                key = key.style(|t, _| button::Style {
                    background: Some(active_bg(t).into()),
                    border: iced::border::rounded(skin(t).metrics.radius.medium),
                    ..Default::default()
                });
            } else {
                key = key.on_press(Action::Menu(Menu::Emoji(target)));
            }
            tooltip(key, text(label).size(13), tooltip::Position::Top)
                .style(|t| container::background(surface(t)))
                .delay(std::time::Duration::from_millis(400))
        };
        let mut tabs =
            row![category("🕘", "最近使用", Tab::Recent)].spacing(f32::from(m.tab_spacing));
        for &(icon, label, values) in CATEGORIES {
            tabs = tabs.push(category(icon, label, Tab::Category(values)));
        }
        let values = match tab {
            Tab::Recent => self.recent_emoji.items(),
            Tab::Category(values) => values,
        };
        let rows = column(values.chunks(8).map(|items| {
            row(items.iter().map(|&emoji| {
                glyph(emoji, metrics.font.emoji, side)
                    .on_press(Action::InsertEmoji(emoji))
                    .into()
            }))
            .spacing(spacing)
            .into()
        }))
        .spacing(spacing);
        let mut grid = column![].width(side * 8. + spacing * 7.);
        if values.is_empty() {
            grid = grid.push(container(hint("暂无最近使用的表情")).center(iced::Fill));
        } else {
            grid = grid.push(
                scrollable(rows)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new().width(4).scroller_width(4),
                    ))
                    .height(iced::Fill),
            );
        }
        column![tabs, grid.height(side * 5. + spacing * 4.)]
            .spacing(f32::from(m.spacing))
            .into()
    }
}
