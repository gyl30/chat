mod selection;
mod tools;

use chat_ui_core::{Action, Channel, Message, Receipt, SidebarRow as Room, theme::Preference};
use gpui::{
    App, ClickEvent, Context, Div, Window, canvas, div, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb,
};
use gpui_component::{
    Disableable, IconName, Sizable, StyledExt, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};

use super::{Desktop, Intent, Page};
use Intent::Command;

#[derive(Clone)]
struct DragRoom(i64, String);

impl Render for DragRoom {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .px_3()
            .py_1()
            .bg(gpui::black().opacity(0.75))
            .text_color(gpui::white())
            .child(self.1.clone())
    }
}

fn wallpaper(
    pattern: chat_ui_core::theme::Pattern<std::sync::Arc<gpui::RenderImage>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let [start, end] = pattern.gradient.map(|c| rgb(c.0));
            window.paint_quad(gpui::fill(
                bounds,
                linear_gradient(
                    135.,
                    linear_color_stop(start, 0.),
                    linear_color_stop(end, 1.),
                ),
            ));
            let tile = gpui::size(px(pattern.size), px(pattern.size));
            for (x, y) in pattern.origins(bounds.size.width.into(), bounds.size.height.into()) {
                let origin = bounds.origin + point(px(x), px(y));
                let target = gpui::Bounds::new(origin, tile);
                let _ = window.paint_image(
                    bounds,
                    target,
                    Default::default(),
                    pattern.image.clone(),
                    0,
                    false,
                );
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub fn theme(
    preference: Preference,
    window: &mut Window,
    cx: &mut App,
) -> &'static chat_ui_core::theme::Theme {
    let mode = preference.resolve(ThemeMode::from(window.appearance()).is_dark());
    let skin = mode.theme(false);
    let c = &skin.colors;
    Theme::change(
        if mode == Preference::Dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        Some(window),
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_size = px(skin.metrics.font.body.into());
        theme.font_family = skin.metrics.font.families[0].clone().into();
        theme.radius = px(skin.metrics.radius.medium.into());
        theme.radius_lg = px(skin.metrics.radius.large.into());
        let colors = &mut theme.colors;
        colors.background = rgb(c.surface.0).into();
        colors.foreground = rgb(c.text.0).into();
        colors.muted_foreground = rgb(c.text_secondary.0).into();
        colors.border = rgb(c.border.0).into();
        colors.input = rgb(c.input_border.0).into();
        colors.primary = rgb(c.accent.0).into();
        colors.ring = rgb(c.focus.0).into();
        colors.primary_foreground = rgb(c.on_accent.0).into();
        colors.button_primary = colors.primary;
        colors.button_primary_hover = rgb(c.accent_hover.0).into();
        colors.button_primary_active = rgb(c.accent_pressed.0).into();
        colors.button_primary_foreground = colors.primary_foreground;
        colors.button = rgb(c.subtle.0).into();
        colors.button_foreground = rgb(c.link.0).into();
        colors.button_hover = rgb(c.selected.0).into();
    });
    skin
}

fn button(cx: &Context<Desktop>, label: &'static str, intent: Intent) -> Button {
    control(cx, label, intent).label(label)
}

fn control(cx: &Context<Desktop>, label: &'static str, intent: Intent) -> Button {
    Button::new(label).on_click(cx.listener(move |this, _, window, cx| {
        this.handle(intent.clone(), window, cx);
    }))
}

fn heading(title: impl Into<String>) -> Div {
    div()
        .min_w_0()
        .truncate()
        .font_semibold()
        .text_lg()
        .child(title.into())
}

impl Desktop {
    fn hint(&self, label: impl Into<String>) -> Div {
        div()
            .text_sm()
            .text_color(rgb(self.skin.colors.text_secondary.0))
            .child(label.into())
    }

    fn shows_conversation(&self) -> bool {
        matches!(self.page, Page::Conversation | Page::ChannelSettings)
    }

    fn app_title(&self) -> Div {
        let skin = self.skin;
        let title = &skin.metrics.title_bar;
        let state = self.chat.state();
        let status = if state.online { "在线" } else { "重连中" };
        let bar = h_flex()
            .flex_none()
            .h(px(title.height.into()))
            .text_size(px(skin.metrics.font.small.into()));
        if !title.show_title {
            return bar
                .justify_end()
                .px(px(title.margins[0].into()))
                .bg(rgb(skin.colors.chat_title_bar.0))
                .border_b_1()
                .border_color(rgb(skin.colors.border.0))
                .text_color(rgb(skin.colors.text_secondary.0))
                .child(div().min_w_0().truncate().child(state.username.clone()))
                .child(div().flex_none().child(format!(" · {status}")));
        }

        let background = canvas(
            |_, _, _| (),
            move |mut row, _, window, _| {
                row.size.height = px(1.);
                for color in &skin.title_strip {
                    window.paint_quad(gpui::fill(row, rgb(color.0)));
                    row.origin.y += px(1.);
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full();
        bar.relative()
            .text_color(rgb(skin.title_ink.0))
            .child(background)
            .child(
                h_flex()
                    .w_full()
                    .px(px(title.margins[0].into()))
                    .when(title.center_title, |row| row.justify_center())
                    .child(
                        div()
                            .font_semibold()
                            .text_size(px(skin.metrics.font.title.into()))
                            .child("Chat"),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(title.margins[0].into()))
                    .child(status),
            )
    }

    fn header(&self) -> Div {
        let [start, end] = self.skin.header;
        let bar = h_flex()
            .h(px(self.skin.metrics.sidebar.header_height().into()))
            .flex_none()
            .border_b_1()
            .border_color(rgb(self.skin.colors.border.0));
        if start == end {
            bar.bg(rgb(start.0))
        } else {
            bar.bg(linear_gradient(
                180.,
                linear_color_stop(rgb(start.0), 0.),
                linear_color_stop(rgb(end.0), 1.),
            ))
        }
    }

    fn title_header(&self) -> Div {
        let m = &self.skin.metrics;
        let inset = (m.chat.title_button - m.chat.title_icon) / 2;
        self.header()
            .pl(px((m.message.side_margin + inset).into()))
            .pr(px(16.))
            .gap(px((m.chat.header_spacing + inset).into()))
            .justify_between()
    }

    fn account_input(&self, cx: &Context<Self>) -> Input {
        let input = Input::new(&self.username).tab_index(2);
        let state = self.chat.state();
        if self.registering() || state.recent_accounts.is_empty() {
            return input;
        }
        let owner = cx.weak_entity();
        let accounts = state.recent_accounts.clone();
        input.suffix(
            Button::new("recent-accounts")
                .icon(IconName::ChevronDown)
                .tooltip("最近账号")
                .tab_index(4)
                .ghost()
                .small()
                .disabled(state.connecting)
                .dropdown_menu(move |menu, _, _| {
                    accounts.iter().fold(menu, |menu, name| {
                        let owner = owner.clone();
                        let intent = Intent::SelectAccount(name.clone());
                        menu.item(PopupMenuItem::new(name.clone()).on_click(
                            move |_, window, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.handle(intent.clone(), window, cx);
                                });
                            },
                        ))
                    })
                }),
        )
    }

    fn login(&self, cx: &Context<Self>) -> Div {
        let busy = self.chat.state().connecting;
        let field = |label: &'static str, input: Input| {
            v_flex()
                .gap_1()
                .child(self.hint(label))
                .child(input.aria_label(label).disabled(busy))
        };
        v_flex().flex_1().items_center().justify_center().child(
            v_flex()
                .w(px(400.))
                .p_8()
                .gap_4()
                .rounded(px(self.skin.metrics.radius.dialog.into()))
                .bg(rgb(self.skin.colors.panel.0))
                .border_1()
                .border_color(rgb(self.skin.colors.border.0))
                .child(
                    div()
                        .text_3xl()
                        .font_bold()
                        .text_color(rgb(self.skin.colors.link.0))
                        .child("Chat"),
                )
                .child(field("服务器", Input::new(&self.server).tab_index(1)))
                .child(field("账号", self.account_input(cx)))
                .child(field("密码", Input::new(&self.password).tab_index(3)))
                .when(self.registering(), |form| {
                    form.child(field(
                        "确认密码",
                        Input::new(&self.confirmation).tab_index(4),
                    ))
                })
                .child(
                    h_flex()
                        .pt_2()
                        .gap_3()
                        .child(
                            button(
                                cx,
                                if busy {
                                    "连接中…"
                                } else if self.registering() {
                                    "创建账号"
                                } else {
                                    "登录"
                                },
                                Intent::Login,
                            )
                            .primary()
                            .flex_1()
                            .disabled(busy),
                        )
                        .child(
                            button(
                                cx,
                                if self.registering() {
                                    "返回登录"
                                } else {
                                    "注册"
                                },
                                Intent::ToggleRegistration,
                            )
                            .flex_1()
                            .disabled(busy),
                        ),
                ),
        )
    }

    fn avatar(&self, initial: &str, index: usize, size: u16) -> Div {
        h_flex()
            .flex_none()
            .justify_center()
            .size(px(size.into()))
            .rounded(px(f32::from(size)
                * f32::from(self.skin.metrics.radius.avatar_percent)
                / 100.))
            .border(px(self.skin.metrics.radius.avatar_frame.into()))
            .border_color(rgb(self.skin.colors.avatar_frame.0))
            .text_size(px(13.))
            .bg(rgb(self.skin.avatars[index].0))
            .text_color(rgb(self.skin.colors.avatar_text.0))
            .font_semibold()
            .child(initial.to_owned())
    }

    fn room(&self, room: &Room, navigating: bool, cx: &Context<Self>) -> impl IntoElement {
        let id = room.id;
        let key = room.key.clone();
        let skin = self.skin;
        let selected = self.shows_conversation()
            && (room.selected || (!navigating && id > 0 && self.chat.state().active == id));
        let metrics = &skin.metrics.conversation;
        let font = &skin.metrics.font;
        let c = &skin.colors;
        let background = if selected { c.selected } else { c.chat_sidebar };
        let hover = if selected { c.selected } else { c.surface };
        let (badge, ink) = if selected && Theme::global(cx).is_dark() {
            (c.text, c.selected)
        } else {
            (c.accent, c.on_accent)
        };
        let name_height = px((metrics.preview_top - metrics.name_top).into());
        let badge_height = px(metrics.unread_height.into());
        let avatar = self
            .avatar(&room.initial, room.avatar_index, metrics.avatar)
            .relative()
            .text_size(px(17.))
            .when(room.peer_online, |avatar| {
                avatar.child(
                    div()
                        .absolute()
                        .bottom(px(-2.))
                        .right(px(-2.))
                        .size(px(12.))
                        .rounded_full()
                        .bg(rgb(c.online.0))
                        .border_2()
                        .border_color(rgb(background.0))
                        .group_hover("room", |style| style.border_color(rgb(hover.0))),
                )
            });
        h_flex()
            .id(gpui::SharedString::from(key.clone()))
            .when(key.starts_with('r'), |row| {
                row.on_drag(DragRoom(id, room.title.clone()), |item, _, _, cx| {
                    cx.new(|_| item.clone())
                })
            })
            .when(key.starts_with(['f', 'r']), |row| {
                let target = key.clone();
                row.on_drop(cx.listener(move |this, source: &DragRoom, window, cx| {
                    if id != source.0
                        && let Some(folder) = this.chat.state().drop_folder(&target)
                    {
                        this.update_chat(
                            Some(Action::MoveRoom {
                                id: source.0,
                                folder,
                            }),
                            window,
                            cx,
                        );
                    }
                }))
            })
            .group("room")
            .flex_none()
            .h(px(metrics.row_height.into()))
            .pl(px(metrics.left.into()))
            .pr(px(metrics.right.into()))
            .cursor_pointer()
            .bg(rgb(background.0))
            .hover(|style| style.bg(rgb(hover.0)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.handle(Command(Action::Sidebar { key: key.clone() }), window, cx);
            }))
            .child(avatar)
            .child(
                v_flex()
                    .h_full()
                    .pt(px(metrics.name_top.into()))
                    .ml(px(
                        (metrics.text_left - metrics.left - metrics.avatar).into()
                    ))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .h(name_height)
                            .text_size(px(font.title.into()))
                            .font_semibold()
                            .child(room.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(font.meta.into()))
                            .text_color(rgb(c.text_muted.0))
                            .truncate()
                            .child(room.preview.clone()),
                    ),
            )
            .child(
                v_flex()
                    .flex_none()
                    .items_end()
                    .h_full()
                    .pt(px(metrics.name_top.into()))
                    .ml(px(8.))
                    .text_size(px(font.small.into()))
                    .child(
                        div()
                            .h(name_height)
                            .text_color(rgb(c.text_muted.0))
                            .child(room.time.clone()),
                    )
                    .when(!room.unread_label.is_empty(), |col| {
                        col.child(
                            h_flex()
                                .bg(rgb(badge.0))
                                .text_color(rgb(ink.0))
                                .font_semibold()
                                .px(px(metrics.unread_padding.into()))
                                .min_w(badge_height)
                                .h(badge_height)
                                .justify_center()
                                .rounded_full()
                                .child(room.unread_label.clone()),
                        )
                    }),
            )
    }

    fn appearance_menu(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        let selected = self.preference;
        Button::new("appearance")
            .label(format!("外观 · {selected}"))
            .small()
            .w_full()
            .dropdown_menu(move |menu, _, _| {
                Preference::ALL.into_iter().fold(menu, |menu, mode| {
                    let owner = owner.clone();
                    menu.item(
                        PopupMenuItem::new(mode.label())
                            .checked(mode == selected)
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.preference = mode;
                                    this.skin = theme(mode, window, cx);
                                    if let Err(e) = mode.save() {
                                        eprintln!("无法保存主题：{e}");
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
    }

    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let state = self.chat.state();
        let bar = &self.skin.metrics.sidebar;
        let title = &self.skin.metrics.title_bar;
        let expanded = self.shows_conversation() && !title.show_title;
        let [left, top, right, bottom] = bar.header_margins;
        let navigating = state.sidebar.iter().any(|r| r.selected);
        let mut rooms = state.sidebar.iter().peekable();
        v_flex()
            .w(px(f32::from(bar.width) + 1.))
            .flex_none()
            .h_full()
            .bg(rgb(self.skin.colors.chat_sidebar.0))
            .border_r_1()
            .border_color(rgb(self.skin.colors.border.0))
            .child(
                self.header()
                    .when(expanded, |row| {
                        row.h(px((bar.header_height() + title.height).into()))
                    })
                    .pl(px(left.into()))
                    .pt(px(top.into()))
                    .pr(px(right.into()))
                    .pb(px(bottom.into()))
                    .gap(px(bar.header_spacing.into()))
                    .child(
                        control(cx, "主菜单", Intent::ToggleAccount)
                            .icon(IconName::Menu)
                            .tooltip("主菜单")
                            .ghost()
                            .with_size(px(bar.menu_button.into())),
                    )
                    .child(
                        Input::new(&self.room_filter)
                            .when(expanded, |input| input.large())
                            .aria_label("搜索会话")
                            .prefix(IconName::Search)
                            .cleanable(true)
                            .min_w_0()
                            .flex_1(),
                    )
                    .child(
                        control(cx, "发现频道", Intent::Discover)
                            .icon(IconName::Plus)
                            .tooltip("发现频道")
                            .ghost()
                            .with_size(px(bar.add_button.into())),
                    ),
            )
            .when(self.account_open, |col| {
                let status = if state.online {
                    "在线"
                } else {
                    "正在重连…"
                };
                col.child(
                    v_flex()
                        .flex_none()
                        .px_3()
                        .pb_2()
                        .gap_2()
                        .when(!self.shows_conversation() || title.show_title, |menu| {
                            menu.child(
                                h_flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(heading(&state.username))
                                    .when(!self.shows_conversation(), |row| {
                                        row.child(self.hint(status))
                                    }),
                            )
                        })
                        .child(button(cx, "工具", Command(Action::Tools)).small().w_full())
                        .child(self.appearance_menu(cx))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    button(cx, "刷新", Command(Action::Refresh))
                                        .icon(IconName::RefreshCw)
                                        .ghost()
                                        .small(),
                                )
                                .child(
                                    button(cx, "退出登录", Command(Action::Logout))
                                        .ghost()
                                        .small(),
                                ),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("rooms")
                    .track_scroll(&self.rooms)
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .when(rooms.peek().is_none(), |list| {
                        let hint = if self.room_filter.read(cx).value().trim().is_empty() {
                            "暂无会话，点 + 发现频道"
                        } else {
                            "没有匹配的会话"
                        };
                        list.child(self.hint(hint).p_3())
                    })
                    .children(rooms.map(|r| self.room(r, navigating, cx))),
            )
    }

    fn channel(&self, channel: &Channel, cx: &Context<Self>) -> impl IntoElement {
        let id = channel.id;
        let (label, action) = if channel.subscribed {
            ("打开", Action::Open { id })
        } else {
            ("订阅", Action::Subscribe { id })
        };
        h_flex()
            .id(("channel", id as u64))
            .flex_none()
            .p_4()
            .gap_3()
            .rounded(px(self.skin.metrics.radius.large.into()))
            .bg(rgb(self.skin.colors.panel.0))
            .child(
                v_flex()
                    .min_w_0()
                    .gap_1()
                    .flex_1()
                    .child(
                        div()
                            .font_semibold()
                            .truncate()
                            .child(channel.title.clone()),
                    )
                    .child(self.hint(&channel.detail).truncate()),
            )
            .child(button(cx, label, Command(action)).when(!channel.subscribed, |b| b.primary()))
    }

    fn channels(&self, cx: &Context<Self>) -> Div {
        let state = self.chat.state();
        v_flex()
            .flex_1()
            .min_w_0()
            .child(
                self.title_header()
                    .h(px(68.))
                    .child(heading("公开频道"))
                    .child(button(cx, "返回会话", Intent::Navigate(Page::Conversation)).ghost()),
            )
            .child(
                h_flex()
                    .p_5()
                    .gap_3()
                    .child(
                        Input::new(&self.query)
                            .aria_label("搜索公开频道")
                            .prefix(IconName::Search)
                            .flex_1(),
                    )
                    .child(button(cx, "搜索", Intent::Discover).primary()),
            )
            .child(
                v_flex()
                    .id("channels")
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .px_5()
                    .gap_2()
                    .children(state.channels.iter().map(|c| self.channel(c, cx)))
                    .when(state.channels.is_empty(), |list| {
                        list.child(self.hint("暂无公开频道"))
                    })
                    .when(state.more_channels, |list| {
                        list.child(button(cx, "加载更多", Command(Action::MoreChannels)))
                    }),
            )
            .child(
                h_flex()
                    .p_5()
                    .gap_3()
                    .when(self.page == Page::Channels, |row| {
                        row.child(
                            button(cx, "创建频道", Intent::Navigate(Page::CreateChannel))
                                .icon(IconName::Plus)
                                .ghost(),
                        )
                    })
                    .when(self.page == Page::CreateChannel, |row| {
                        row.child(Input::new(&self.title).aria_label("新频道名称").flex_1())
                            .child(button(cx, "取消", Intent::Navigate(Page::Channels)))
                            .child(button(cx, "创建", Intent::Create).primary())
                    }),
            )
    }

    fn conversation(&self, cx: &Context<Self>) -> Div {
        let state = self.chat.state();
        let font = &self.skin.metrics.font;
        let body = v_flex()
            .flex_1()
            .min_w_0()
            .when(!self.skin.metrics.title_bar.show_title, |col| {
                col.child(self.app_title())
            });
        if state.active == 0 {
            return body.child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(heading(&state.read_only_hint))
                    .child(button(cx, "浏览公开频道", Intent::Discover).primary()),
            );
        }
        body.child(
            self.title_header()
                .child(
                    h_flex()
                        .min_w_0()
                        .gap(px(self.skin.metrics.chat.header_spacing.into()))
                        .child(self.avatar(
                            &state.initial,
                            state.avatar_index,
                            self.skin.metrics.chat.title_icon,
                        ))
                        .child(
                            v_flex()
                                .min_w_0()
                                .child(
                                    heading(&state.title)
                                        .text_size(px(font.large.into()))
                                        .line_height(px(f32::from(font.large) * 1.4)),
                                )
                                .when(!state.subtitle.is_empty(), |col| {
                                    col.child(
                                        self.hint(&state.subtitle)
                                            .text_size(px(font.meta.into()))
                                            .line_height(px(f32::from(font.meta) * 1.4))
                                            .truncate(),
                                    )
                                }),
                        ),
                )
                .when(!state.selected.is_empty(), |row| {
                    row.child(
                        control(cx, "已选消息", Command(Action::SelectionMenu))
                            .label(format!("已选 {} 条", state.selected.len()))
                            .ghost(),
                    )
                })
                .when(state.can_go_back, |row| {
                    row.child(button(cx, "返回原位", Command(Action::GoBack)).ghost())
                })
                .when(state.more_newer, |row| {
                    row.child(button(cx, "下一页", Command(Action::Newer)).ghost())
                        .child(button(cx, "最新", Command(Action::Latest)).ghost())
                })
                .when(state.channel, |row| {
                    row.child(
                        button(cx, "频道设置", Intent::Navigate(Page::ChannelSettings)).ghost(),
                    )
                }),
        )
        .when_some(state.pin.as_ref(), |col, pin| {
            let message = pin.message;
            col.child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .child(
                        control(
                            cx,
                            "置顶消息",
                            Command(Action::Locate {
                                id: state.active,
                                message,
                            }),
                        )
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(div().truncate().child(pin.summary.clone()))
                        .disabled(!state.online),
                    )
                    .when(pin.can_unpin, |row| {
                        row.child(
                            button(cx, "取消置顶消息", Command(Action::Unpin { message }))
                                .ghost()
                                .disabled(!state.online),
                        )
                    }),
            )
        })
        .when(self.page == Page::ChannelSettings, |col| {
            let (prompt, label, action) = if state.owner {
                (
                    "删除此频道后无法恢复，确认删除？",
                    "确认删除",
                    Action::DeleteChannel,
                )
            } else {
                (
                    "退订后将不再接收此频道的消息，确认退订？",
                    "确认退订",
                    Action::Unsubscribe,
                )
            };
            col.child(
                h_flex()
                    .px_5()
                    .py_3()
                    .gap_2()
                    .bg(rgb(self.skin.colors.panel.0))
                    .child(div().flex_1().child(prompt))
                    .child(button(cx, "取消", Intent::Navigate(Page::Conversation)))
                    .child(button(cx, label, Command(action)).danger()),
            )
        })
        .child(
            v_flex()
                .relative()
                .flex_1()
                .min_h_0()
                .when_some(
                    self.wallpaper
                        .pattern(state.background, self.skin, |w, h, mut pixels| {
                            for px in pixels.as_chunks_mut::<4>().0 {
                                px.swap(0, 2)
                            }
                            let image = image::RgbaImage::from_raw(w, h, pixels).unwrap();
                            std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(image)]))
                        }),
                    |feed, pattern| feed.child(wallpaper(pattern)),
                )
                .child(
                    v_flex()
                        .id("timeline")
                        .track_scroll(&self.timeline)
                        .overflow_y_scroll()
                        .min_h_0()
                        .flex_1()
                        .px(px(self.skin.metrics.message.side_margin.into()))
                        .when(state.more_history, |list| {
                            list.child(h_flex().justify_center().flex_none().child(
                                button(cx, "加载历史消息", Command(Action::History)).ghost(),
                            ))
                        })
                        .when(state.feed().next().is_none(), |list| {
                            let hint = if state.loading {
                                "正在加载…"
                            } else {
                                "暂无消息"
                            };
                            list.child(self.hint(hint).text_center())
                        })
                        .children(state.feed().map(|m| self.bubble(m, cx))),
                ),
        )
        .when(state.writable && !state.reply_preview.is_empty(), |col| {
            col.child(
                h_flex()
                    .flex_none()
                    .gap_3()
                    .px_4()
                    .py_1()
                    .bg(rgb(self.skin.colors.panel.0))
                    .child(
                        self.hint(&state.reply_preview)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        button(cx, "取消回复", Command(Action::ReplyTo { message: 0 }))
                            .ghost()
                            .small(),
                    ),
            )
        })
        .child(
            h_flex()
                .gap_3()
                .bg(rgb(self.skin.colors.panel.0))
                .p_4()
                .border_t_1()
                .border_color(rgb(self.skin.colors.border.0))
                .when(state.writable, |row| {
                    row.child(
                        gpui_component::input::Textarea::new(&self.draft)
                            .aria_label("消息")
                            .flex_1(),
                    )
                    .child(
                        button(
                            cx,
                            if state.markdown { "✓ MD" } else { "MD" },
                            Command(Action::Markdown),
                        )
                        .small(),
                    )
                    .child(button(cx, "表情", Command(Action::Emoji)).small())
                    .child(button(cx, "@", Command(Action::Mention)).small())
                    .child(button(cx, "附件", Command(Action::Attach)).small())
                    .child(
                        button(cx, "发送", Intent::Send)
                            .icon(IconName::ArrowUp)
                            .primary(),
                    )
                })
                .when(!state.writable, |row| {
                    row.child(self.hint(&state.read_only_hint))
                }),
        )
    }

    fn bubble_tail(&self, mine: bool, fill: gpui::Rgba) -> impl IntoElement + use<> {
        let m = &self.skin.metrics.message;
        let width = f32::from(m.tail_width);
        let height = f32::from(m.tail_height);
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let (edge, direction) = if mine {
                    (bounds.bottom_right(), 1.)
                } else {
                    (bounds.bottom_left(), -1.)
                };
                let at = |x: f32, y| edge + point(px(direction * x - 0.5), px(y - 0.5));
                let mut path = gpui::PathBuilder::fill();
                path.move_to(at(-4., -height));
                path.cubic_bezier_to(at(width, 0.), at(-1.5, -4.5), at(0.5, -1.5));
                path.cubic_bezier_to(at(-4., -2.), at(1.5, 0.3), at(-1., -0.3));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, fill);
                }
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full()
    }

    fn receipt(&self, status: Receipt) -> impl IntoElement + use<> {
        let c = &self.skin.colors;
        let color = match status {
            Receipt::Sent => c.message_muted,
            Receipt::Read => c.read,
        };
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut path = gpui::PathBuilder::default().with_style(gpui::PathStyle::Stroke(
                    gpui::StrokeOptions {
                        line_width: 1.4,
                        line_cap: gpui::LineCap::Round,
                        line_join: gpui::LineJoin::Round,
                        ..Default::default()
                    },
                ));
                let at = |x, y| bounds.left_center() + point(px(x), px(y));
                let mut check = |x| {
                    path.move_to(at(x, 0.));
                    path.line_to(at(x + 3., 3.));
                    path.line_to(at(x + 8., -3.));
                };
                if status == Receipt::Read {
                    check(0.);
                }
                check(5.);
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(color.0));
                }
            },
        )
        .flex_none()
        .w(px(17.))
        .h(px(10.))
    }

    fn message_text(&self, message: &Message, cx: &Context<Self>) -> gpui::AnyElement {
        let c = &self.skin.colors;
        let mut highlights = Vec::new();
        let mut fonts = Vec::new();
        let mut links = Vec::new();
        let mut offset = 0;
        for run in &message.rich.runs {
            let range = offset..offset + run.text.len();
            offset = range.end;
            let style = run.style;
            let mut paint = gpui::HighlightStyle {
                font_weight: style.bold.then_some(gpui::FontWeight::BOLD),
                font_style: style.italic.then_some(gpui::FontStyle::Italic),
                strikethrough: style.strike.then_some(gpui::StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
                color: style.quote.then(|| rgb(c.text_secondary.0).into()),
                ..Default::default()
            };
            if style.code {
                fonts.push((range.clone(), "monospace".into()));
                paint.background_color = Some(rgb(c.subtle.0).into());
            }
            if let Some(index) = style.link {
                links.push((range.clone(), index));
                paint.color = Some(rgb(c.link.0).into());
                paint.underline = Some(gpui::UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                });
            }
            highlights.push((range, paint));
        }
        let id = message.id;
        if links.is_empty() && fonts.is_empty() {
            return gpui_base::SelectableText::new(
                ("message-body", id as u64),
                message.body.clone(),
            )
            .highlights(highlights)
            .in_paint_order()
            .into_any_element();
        }
        let text = gpui::StyledText::new(message.body.clone())
            .with_highlights(highlights)
            .with_font_family_overrides(fonts);
        let review = cx.listener(move |this, &index: &usize, window, cx| {
            this.handle(Command(Action::ReviewLink { id, index }), window, cx);
        });
        selection::selectable(
            id as u64,
            message.body.clone().into(),
            text,
            links,
            rgb(c.selected.0).into(),
            review,
        )
        .into_any_element()
    }

    fn picture(
        &self,
        message: i64,
        status: chat_ui_core::PictureStatus,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let [width, height] = chat_ui_core::PICTURE_SIZE.map(|n| px(n.into()));
        let c = &self.skin.colors;
        let frame = h_flex()
            .id(("message-picture", message as u64))
            .flex_none()
            .justify_center()
            .w(width)
            .h(height)
            .rounded(px(4.))
            .bg(rgb(c.subtle.0))
            .text_color(rgb(c.text_secondary.0))
            .text_size(px(self.skin.metrics.font.meta.into()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // 按住修饰键点按由气泡处理为多选。
                if !event.modifiers().modified() {
                    this.update_chat(Some(Action::OpenPicture { message }), window, cx);
                }
            }));
        match self.pictures.get(message) {
            Some(image) => frame.child(gpui::img(image.clone()).w(width).h(height)),
            None => frame.child(status.hint()),
        }
    }

    fn bubble(&self, message: &Message, cx: &Context<Self>) -> Div {
        let c = &self.skin.colors;
        let font = &self.skin.metrics.font;
        let m = &self.skin.metrics.message;
        let attached = px(m.attached_radius.into());
        let avatar = if message.show_avatar {
            self.avatar(&message.initial, message.avatar_index, m.avatar)
        } else {
            div().flex_none().w(px(m.avatar.into()))
        };
        let fill = rgb(if message.mine {
            c.bubble_out
        } else {
            c.bubble_in
        }
        .0);
        let mid = message.id;
        let bubble = v_flex()
            .when(self.chat.state().selected.contains(&mid), |b| {
                b.border_2().border_color(rgb(c.link.0))
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.update_chat(Some(Action::MessageMenu { message: mid }), window, cx);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    let m = event.modifiers;
                    if event.click_count == 2 && m == gpui::Modifiers::default() {
                        cx.stop_propagation();
                        this.update_chat(Some(Action::QuickReply { message: mid }), window, cx);
                    } else if m.control || m.platform || m.shift {
                        cx.stop_propagation();
                        this.update_chat(
                            Some(Action::SelectMessage {
                                message: mid,
                                extend: m.shift,
                            }),
                            window,
                            cx,
                        );
                    }
                }),
            )
            .relative()
            .min_w_0()
            .max_w(px(m.max_width.into()))
            .rounded(px(m.radius.into()))
            .when(message.attached && message.mine, |b| b.rounded_tr(attached))
            .when(message.attached && !message.mine, |b| {
                b.rounded_tl(attached)
            })
            .when(!message.show_avatar && message.mine, |b| {
                b.rounded_br(attached)
            })
            .when(!message.show_avatar && !message.mine, |b| {
                b.rounded_bl(attached)
            })
            .px(px(m.padding_horizontal.into()))
            .py(px(m.padding_vertical.into()))
            .gap(px(m.name_gap.into()))
            .bg(fill)
            .when(message.show_avatar, |col| {
                col.min_h(px(m.avatar.into()))
                    .child(self.bubble_tail(message.mine, fill))
            })
            .when(!message.heading.is_empty(), |col| {
                col.child(
                    div()
                        .font_semibold()
                        .text_color(rgb(c.message_sender.0))
                        .line_height(px((f32::from(font.body) * 1.4).ceil()))
                        .text_size(px(font.meta.into()))
                        .truncate()
                        .child(message.heading.clone()),
                )
            })
            .when_some(message.picture, |col, status| {
                col.child(self.picture(mid, status, cx))
            })
            .child(
                h_flex()
                    .items_end()
                    .gap(px(m.time_gap.into()))
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .line_height(px((f32::from(font.body) * 1.5).floor()))
                            .child(self.message_text(message, cx)),
                    )
                    .when(
                        !message.time.is_empty()
                            || !message.activity.is_empty()
                            || message.receipt.is_some(),
                        |row| {
                            row.child(
                                h_flex()
                                    .flex_none()
                                    .gap(px(3.))
                                    .text_size(px(font.small.into()))
                                    .text_color(rgb(c.message_muted.0))
                                    .when(
                                        !message.time.is_empty() || !message.activity.is_empty(),
                                        |meta| meta.child(message.stamp().into_owned()),
                                    )
                                    .when_some(message.receipt, |meta, receipt| {
                                        meta.child(self.receipt(receipt))
                                    }),
                            )
                        },
                    ),
            );
        let top = if message.attached {
            m.margin_top_attached
        } else {
            m.margin_top
        };
        v_flex()
            .flex_none()
            .when(self.chat.state().first_unread == message.id, |col| {
                col.child(self.hint("未读消息").text_center())
            })
            .when(message.reply_to > 0, |col| {
                let id = self.chat.state().active;
                let target = message.reply_to;
                col.child(
                    Button::new(("quoted", message.id as u64))
                        .label("↩ 查看引用")
                        .ghost()
                        .small()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_chat(
                                Some(Action::Locate {
                                    id,
                                    message: target,
                                }),
                                window,
                                cx,
                            );
                        })),
                )
            })
            .when(!message.day.is_empty(), |col| {
                col.child(
                    h_flex()
                        .justify_center()
                        .pt(px(m.date_margin_top.into()))
                        .pb(px(m.date_margin_bottom.into()))
                        .child(
                            h_flex()
                                .h(px(m.date_height.into()))
                                .px(px(10.))
                                .font_semibold()
                                .rounded_full()
                                .bg(rgb(c.day_pill.0))
                                .text_color(rgb(c.message_muted.0))
                                .text_size(px(font.meta.into()))
                                .child(message.day.clone()),
                        ),
                )
            })
            .child(
                h_flex()
                    .items_end()
                    .pt(px(top.into()))
                    .pb(px(m.margin_bottom.into()))
                    .gap(px((m.avatar_skip - m.avatar).into()))
                    .when(message.mine, |row| row.flex_row_reverse())
                    .child(avatar)
                    .child(bubble),
            )
    }
}
impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.chat.state();
        let tools = state.user != 0 && !state.tools.title.is_empty();
        self.displayed_tail = if !tools && self.page == Page::Conversation && !self.account_open {
            state.messages.last().map(|m| (state.active, m.id))
        } else {
            None
        };
        let content = if state.user == 0 {
            self.login(cx)
        } else if tools {
            self.tools(cx)
        } else {
            h_flex()
                .items_stretch()
                .flex_1()
                .min_h_0()
                .child(self.sidebar(cx))
                .child(match self.page {
                    Page::Channels | Page::CreateChannel => self.channels(cx),
                    Page::Conversation | Page::ChannelSettings => self.conversation(cx),
                })
        };
        v_flex()
            .size_full()
            .bg(rgb(self.skin.colors.canvas.0))
            .text_color(rgb(self.skin.colors.text.0))
            .text_size(px(self.skin.metrics.font.body.into()))
            .when(!tools && !state.notice.is_empty(), |col| {
                col.child(
                    h_flex()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .bg(rgb(self.skin.colors.danger_soft.0))
                        .child(div().flex_1().min_w_0().child(state.notice.clone()))
                        .child(button(cx, "关闭", Command(Action::Dismiss)).ghost().small()),
                )
            })
            .when(
                state.user != 0
                    && !tools
                    && self.shows_conversation()
                    && self.skin.metrics.title_bar.show_title,
                |col| col.child(self.app_title()),
            )
            .child(content)
    }
}
