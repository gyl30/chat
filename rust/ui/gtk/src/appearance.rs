use chat_ui_core::theme::{Preference, TitleBar, css};
use relm4::gtk::{self, gio, prelude::*};

pub struct Appearance {
    provider: gtk::CssProvider,
    preference: Preference,
    desktop: Option<gio::Settings>,
}

impl Appearance {
    pub fn new(notify: relm4::Sender<super::Event>) -> Self {
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &gtk::gdk::Display::default().expect("无法连接显示器"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        // 新版 GNOME 的浅深色偏好可独立于 GTK 主题名称变化。
        let desktop = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
            .filter(|schema| schema.has_key("color-scheme"))
            .map(|schema| gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None));
        if let Some(desktop) = &desktop {
            desktop.connect_changed(Some("color-scheme"), move |_, _| {
                let _ = notify.send(super::Event::SystemTheme);
            });
        }
        Self {
            desktop,
            provider,
            preference: Preference::load(),
        }
    }

    pub fn selector(&self) -> gtk::DropDown {
        let selector = gtk::DropDown::from_strings(&Preference::ALL.map(Preference::label));
        selector.set_selected(self.preference.index() as u32);
        selector.set_tooltip_text(Some("外观主题"));
        selector
    }

    pub fn switch(&mut self, preference: Preference) -> &'static TitleBar {
        self.preference = preference;
        if let Err(e) = preference.save() {
            eprintln!("无法保存主题：{e}");
        }
        self.apply()
    }

    pub fn apply(&self) -> &'static TitleBar {
        let dark = gtk::Settings::default().is_some_and(|s| {
            s.is_gtk_application_prefer_dark_theme()
                || s.gtk_theme_name()
                    .is_some_and(|n| n.to_lowercase().contains("dark"))
        });
        let dark = match self
            .desktop
            .as_ref()
            .map(|s| s.string("color-scheme"))
            .as_deref()
        {
            Some("prefer-dark") => true,
            Some("prefer-light") => false,
            _ => dark,
        };
        let theme = self.preference.theme(dark);
        self.provider
            .load_from_data(&css::render_template(theme, include_str!("style.css")));
        &theme.metrics.title_bar
    }
}
