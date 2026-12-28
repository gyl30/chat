use crate::view::{Ui, active_bg, rgb, skin, surface};
use crate::{Action, Theme};
use iced::widget::{button, container, svg, text, tooltip};

pub enum Icon {
    Menu,
    Add,
    Search,
    Attach,
    Capture,
    Emoji,
    Mic,
    Send,
    Mention,
}

impl Icon {
    pub fn button(
        self,
        label: &'static str,
        action: Action,
        metrics: &chat_theme::Metrics,
    ) -> Ui<'static> {
        let bytes: &[u8] = match self {
            Self::Menu => include_bytes!("../../../qt/resources/icons/menu.svg"),
            Self::Add => include_bytes!("../../../qt/resources/icons/plus.svg"),
            Self::Search => include_bytes!("../../../qt/resources/icons/search.svg"),
            Self::Attach => include_bytes!("../../../qt/resources/icons/attach.svg"),
            Self::Capture => include_bytes!("../../../qt/resources/icons/screenshot.svg"),
            Self::Emoji => include_bytes!("../../../qt/resources/icons/emoji.svg"),
            Self::Mic => include_bytes!("../../../qt/resources/icons/mic.svg"),
            Self::Send => include_bytes!("../../../qt/resources/icons/send.svg"),
            Self::Mention => include_bytes!("../../../qt/resources/icons/at.svg"),
        };

        let size = match self {
            Self::Menu => metrics.sidebar.menu_button,
            Self::Add => metrics.sidebar.add_button,
            Self::Search => metrics.chat.search_button,
            _ => metrics
                .compose
                .button_width
                .min(metrics.compose.button_height),
        };
        let edge = f32::from(size.min(metrics.icon.toolbar));
        let icon = svg(svg::Handle::from_memory(bytes))
            .width(edge)
            .height(edge)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(rgb(match self {
                    Self::Send => skin(theme).colors.link,
                    Self::Menu | Self::Add => skin(theme).colors.navigation_icon,
                    _ => skin(theme).colors.toolbar_icon,
                })),
            });
        let control = button(container(icon).center(f32::from(size)))
            .padding(0)
            .on_press(action)
            .style(|theme, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then(|| active_bg(theme).into()),
                border: iced::border::rounded(skin(theme).metrics.radius.medium),
                ..Default::default()
            });
        tooltip(control, text(label).size(13), tooltip::Position::Top)
            .style(|theme| container::background(surface(theme)))
            .delay(std::time::Duration::from_millis(450))
            .into()
    }
}
