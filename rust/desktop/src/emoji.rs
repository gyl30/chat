use super::*;
use crate::kit::{Look, PanelEvent, Ui, press};
use iced::{
    Pixels,
    widget::{column, container, row, text},
};

use chat_ui_media::emoji::CATEGORIES;
pub use chat_ui_media::emoji::{Recent, Tab};

const COLUMNS: u8 = 8;
const ROWS: u8 = 5;

impl App {
    pub fn insert_emoji(&mut self, value: &'static str) -> Task<Action> {
        use iced::widget::text_editor::{Action as EditAction, Edit};
        self.floating = None;
        self.recent_emoji.remember(value);
        let _ = self.recent_emoji.save();
        if self.can_type() {
            self.edit(EditAction::Edit(Edit::Paste(std::sync::Arc::new(
                value.into(),
            ))));
        }
        operation::focus("compose")
    }

    /// 表情面板的内容、尺寸和位置。
    pub fn emoji_panel(&self, tab: Tab) -> (Ui<'_>, iced::Size) {
        let kit = self.kit();
        let metrics = kit.metrics();
        let sizes = &metrics.emoji;
        let side = f32::from(sizes.button);
        let gap = f32::from(sizes.grid_spacing);
        // Noto Color Emoji 的 128px 位图行框对应 109px 的 em。
        let grid_size = (f32::from(metrics.font.emoji) * 109. / 128.).round();
        let glyph = |value: &'static str, size: f32, height, bottom: u16, look| {
            let label = text(value)
                .font(iced::Font::with_name(&metrics.font.emoji_family))
                .size(size)
                .line_height(Pixels(size * 1.2))
                .shaping(text::Shaping::Advanced);
            let cell = container(label)
                .padding(iced::Padding::ZERO.bottom(f32::from(bottom)))
                .center_x(side)
                .center_y(height);
            press(cell).look(kit, look)
        };
        let category = |icon, label, target| {
            let look = if target == tab {
                Look::ItemSelected
            } else {
                Look::Item
            };
            let key = glyph(
                icon,
                f32::from(metrics.font.meta),
                f32::from(sizes.tab_height),
                0,
                look,
            )
            .on_press(Action::Panel(PanelEvent::Switch(Panel::Emoji(target))));
            kit.tooltip(key, label)
        };
        let tabs = row![category("🕘", "最近使用", Tab::Recent)]
            .extend(
                CATEGORIES
                    .iter()
                    .map(|&(icon, label, values)| category(icon, label, Tab::Category(values))),
            )
            .spacing(f32::from(sizes.tab_spacing));
        let values = match tab {
            Tab::Recent => self.recent_emoji.items(),
            Tab::Category(values) => values,
        };
        let columns = usize::from(COLUMNS);
        let grid = column(values.chunks(columns).take(usize::from(ROWS)).map(|line| {
            row(line.iter().map(|&emoji| {
                glyph(emoji, grid_size, side, 2, Look::Item)
                    .on_press(Action::InsertEmoji(emoji))
                    .into()
            }))
            .spacing(gap)
            .into()
        }))
        .spacing(gap);
        let span = |count: u8| f32::from(count) * (side + gap) - gap;
        let [left, top, right, bottom] = sizes.margins.map(f32::from);
        let spacing = f32::from(sizes.spacing);
        let size = iced::Size::new(
            left + span(COLUMNS) + right + 2.,
            top + f32::from(sizes.tab_height) + spacing + span(ROWS) + bottom + 2.,
        );
        let content = column![tabs, grid]
            .spacing(spacing)
            .padding(view::margins(sizes.margins.map(|margin| margin + 1)));
        (kit.panel_box(content, size), size)
    }
}
