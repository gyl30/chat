//! GTK 样式模板和 WebView 的 CSS 变量均从同一组已解析的主题值生成。
use crate::{Preference, Theme};
use std::fmt::Write;

fn properties(theme: &Theme, mut emit: impl FnMut(&str, &str)) {
    let metrics = &theme.metrics;
    for (name, value) in serde_json::json!(theme.colors).as_object().unwrap() {
        emit(name, value.as_str().unwrap());
    }
    for (index, color) in theme.avatars.iter().enumerate() {
        emit(&format!("avatar-{index}"), &String::from(*color));
    }
    let mut background = String::from("linear-gradient(to bottom");
    for (y, &color) in theme.title_strip.iter().enumerate() {
        write!(background, ", {} {y}.5px", String::from(color)).unwrap();
    }
    background.push(')');
    emit("title-background", &background);
    emit("title-ink", &String::from(theme.title_ink));
    emit(
        "title-border",
        &String::from(*theme.title_strip.last().unwrap()),
    );
    emit("header-start", &String::from(theme.header[0]));
    emit("header-end", &String::from(theme.header[1]));
    emit(
        "avatar-round",
        &format!("{}%", metrics.radius.avatar_percent),
    );
    for (name, size) in [
        ("title-height", metrics.title_bar.height),
        ("title-button", metrics.chat.title_button),
        ("header-height", metrics.sidebar.header_height()),
        ("header-spacing", metrics.chat.header_spacing),
        ("tail-width", metrics.message.tail_width),
        ("tail-height", metrics.message.tail_height),
        ("date-height", metrics.message.date_height),
        ("date-top", metrics.message.date_margin_top),
        ("date-bottom", metrics.message.date_margin_bottom),
        ("message-top", metrics.message.margin_top),
        ("message-bottom", metrics.message.margin_bottom),
        ("message-attached", metrics.message.margin_top_attached),
        ("sidebar-menu", metrics.sidebar.menu_button),
        ("sidebar-add", metrics.sidebar.add_button),
        ("sidebar-gap", metrics.sidebar.header_spacing),
        ("sidebar-left", metrics.sidebar.header_margins[0]),
        ("sidebar-right", metrics.sidebar.header_margins[2]),
        ("sidebar-width", metrics.sidebar.width),
        ("room-height", metrics.conversation.row_height),
        ("room-avatar", metrics.conversation.avatar),
        ("unread-height", metrics.conversation.unread_height),
        ("unread-padding", metrics.conversation.unread_padding),
        ("title-avatar", metrics.chat.title_icon),
        ("message-avatar", metrics.message.avatar),
        ("avatar-skip", metrics.message.avatar_skip),
        ("message-max", metrics.message.max_width),
        ("message-margin", metrics.message.side_margin),
        ("message-joined", metrics.message.attached_radius),
        ("time-gap", metrics.message.time_gap),
    ] {
        emit(name, &format!("{size}px"));
    }
    let families = metrics
        .font
        .families
        .iter()
        .map(|f| format!("{f:?}"))
        .collect::<Vec<_>>()
        .join(",");
    emit("fonts", &families);
    for (name, size) in [
        ("avatar-frame-width", metrics.radius.avatar_frame),
        ("small", metrics.font.small),
        ("title", metrics.font.title),
        ("body", metrics.font.body),
        ("meta", metrics.font.meta),
        ("large", metrics.font.large),
        ("display", metrics.font.display),
        ("radius", metrics.radius.medium),
        ("dialog", metrics.radius.dialog),
        ("bubble", metrics.message.radius),
        ("pad-x", metrics.message.padding_horizontal),
        ("pad-y", metrics.message.padding_vertical),
        ("gap", metrics.message.name_gap),
    ] {
        emit(name, &format!("{size}px"));
    }
}

fn wallpaper_rules(theme: &Theme, css: &mut String) {
    let pattern = crate::background::pattern_uri(theme);
    for choice in crate::Background::ALL {
        if choice != crate::Background::Solid {
            let [start, end] = choice.gradient(theme).map(String::from);
            write!(css, ".wallpaper-{} {{background-image: url(\"{pattern}\"), linear-gradient(to bottom right, {start}, {end});}}", choice.name()).unwrap();
        }
    }
}

pub fn render_template(theme: &Theme, template: &str) -> String {
    let mut css = template.to_owned();
    properties(theme, |name, value| {
        css = css.replace(&format!("{{{name}}}"), value);
    });
    wallpaper_rules(theme, &mut css);
    css
}

fn rule(mode: Preference) -> String {
    let scheme = if mode == Preference::Dark {
        "dark"
    } else {
        "light"
    };
    let mut css = format!(":root {{ color-scheme: {scheme};");
    let theme = mode.theme(false);
    properties(theme, |name, value| {
        write!(css, "--{name}:{value};").unwrap();
    });
    css.push_str(match mode {
        Preference::Xp => {
            "
            --filter-border:var(--input_border);
            --filter-radius:0;"
        }
        Preference::Aqua => {
            "
            --title-weight:400;
            --filter-border:#8c8c8c #a6a6a6 #a6a6a6;
            --filter-radius:11px;
            --header-border:#8f8f8f;"
        }
        Preference::Platinum => {
            "
            --title-label:var(--chat_title_bar);
            --filter-border:#555 #bbb #bbb #555;
            --filter-radius:0;
            --header-border:#777;"
        }
        _ => "",
    });
    if theme.metrics.title_bar.center_title {
        css.push_str("--title-align:center;");
    }
    write!(
        css,
        "--background-pattern:url(\"{}\");",
        crate::background::pattern_uri(theme)
    )
    .unwrap();
    css.push('}');
    css
}

pub fn theme_rules(preference: Preference) -> Vec<String> {
    let mut rules = vec![rule(preference.resolve(false))];
    if preference == Preference::System {
        rules.push(format!(
            "@media (prefers-color-scheme: dark) {{ {} }}",
            rule(Preference::Dark)
        ));
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_follows_media_query_and_manual_modes_do_not() {
        let rules = theme_rules(Preference::System);
        assert_eq!(rules[0], rule(Preference::Light));
        // WebView 的 insertRule 一次只接受一条完整的样式规则。
        assert_eq!(rules[0].matches('}').count(), 1);
        assert!(rules[0].contains("--background-pattern:url("));
        assert!(rules[1].starts_with("@media (prefers-color-scheme: dark)"));
        assert!(rules[1].contains(&rule(Preference::Dark)));
        for mode in &Preference::ALL[1..] {
            assert_eq!(theme_rules(*mode).len(), 1);
        }
    }
}
