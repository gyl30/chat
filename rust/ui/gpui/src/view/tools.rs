use chat_ui_core::{Action, ToolKind, ToolRow};
use gpui::{Context, Div, div, prelude::*, px, rgb};
use gpui_component::StyledExt;
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, Textarea},
    label::Label,
    v_flex,
};

use super::{Command, Desktop, button, heading};
use crate::ToolWidget;

impl Desktop {
    pub(super) fn tools(&self, cx: &Context<Self>) -> Div {
        let page = &self.chat.state().tools;
        let generation = page.generation;
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                self.title_header()
                    .h(px(68.))
                    .child(button(cx, "返回", Command(Action::ToolBack { generation })).ghost())
                    .child(heading(&page.title).flex_1())
                    .when(page.busy, |bar| bar.child(self.hint("处理中…")))
                    .child(button(cx, "关闭", Command(Action::ToolClose { generation })).ghost()),
            )
            .when(!page.error.is_empty(), |col| {
                col.child(
                    div()
                        .px_5()
                        .py_2()
                        .text_color(rgb(self.skin.colors.danger.0))
                        .bg(rgb(self.skin.colors.danger_soft.0))
                        .child(page.error.clone()),
                )
            })
            .child(
                v_flex()
                    .id(("tools", generation as u64))
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .p_5()
                    .gap_3()
                    .children(
                        page.rows
                            .iter()
                            .enumerate()
                            .map(|(i, row)| self.tool_row(i, row, cx)),
                    ),
            )
    }

    fn tool_row(&self, index: usize, row: &ToolRow, cx: &Context<Self>) -> Div {
        let page = &self.chat.state().tools;
        let label = div().font_semibold().child(row.label.clone());
        let content = v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .whitespace_normal()
            .child(label);
        let item = v_flex().flex_none();
        match &self.tool_widgets[index] {
            ToolWidget::Input(field) => {
                return item.child(
                    content.child(
                        Input::new(field)
                            .aria_label(row.label.clone())
                            .disabled(page.busy),
                    ),
                );
            }
            ToolWidget::Text(field) => {
                return item.child(
                    content.child(
                        Textarea::new(field)
                            .aria_label(row.label.clone())
                            .disabled(page.busy),
                    ),
                );
            }
            ToolWidget::Image(image, drag) => {
                let size = image.size(0);
                let preview = gpui::img(image.clone())
                    .w(px(size.width.0 as f32))
                    .h(px(size.height.0 as f32));
                if row.kind == ToolKind::Image {
                    return item.child(content.child(preview));
                }
                let generation = page.generation;
                let origin =
                    std::rc::Rc::new(std::cell::Cell::new(gpui::Point::<gpui::Pixels>::default()));
                let bounds = origin.clone();
                let tracker = gpui::canvas(move |b, _, _| bounds.set(b.origin), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full();
                let sample = move |position: gpui::Point<gpui::Pixels>| {
                    let p = position - origin.get();
                    [p.x.into(), p.y.into()]
                };
                let begin = drag.clone();
                let sketch = page.sketch;
                let overlay = drag.borrow().overlay.clone();
                let start = sample.clone();
                let path = drag.clone();
                let update = sample.clone();
                let drag = drag.clone();
                let finish = move |this: &mut Self,
                                   event: &gpui::MouseUpEvent,
                                   window: &mut gpui::Window,
                                   cx: &mut Context<Self>| {
                    let mut points = {
                        let mut state = drag.borrow_mut();
                        state.clear_image(window, cx);
                        std::mem::take(&mut state.points)
                    };
                    if let Some(start) = points.first() {
                        let end = sample(event.position);
                        if sketch.is_none() && *start == end {
                            cx.notify();
                            return;
                        }
                        points.push(end);
                        this.handle(
                            Command(Action::ToolStroke { generation, points }),
                            window,
                            cx,
                        );
                    }
                };
                let surface = div()
                    .relative()
                    .w(px(size.width.0 as f32))
                    .h(px(size.height.0 as f32))
                    .cursor(if sketch.is_some() {
                        gpui::CursorStyle::Crosshair
                    } else if begin.borrow().points.is_empty() {
                        gpui::CursorStyle::OpenHand
                    } else {
                        gpui::CursorStyle::ClosedHand
                    })
                    .when(sketch.is_none(), |surface| {
                        surface.on_scroll(cx.listener(
                            move |this, event: &gpui::ScrollEvent, window, cx| {
                                let dy = event.delta.pixel_delta(px(1.)).y;
                                if dy != px(0.) {
                                    cx.stop_propagation();
                                    this.handle(
                                        Command(Action::ToolZoom {
                                            generation,
                                            zoom_in: dy > px(0.),
                                        }),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        ))
                    })
                    .on_mouse_down(gpui::MouseButton::Left, move |event, window, _| {
                        begin.borrow_mut().points = vec![start(event.position)];
                        window.refresh();
                    })
                    .when_some(sketch, |surface, sketch| {
                        surface.on_mouse_move(cx.listener(
                            move |_, event: &gpui::MouseMoveEvent, window, cx| {
                                let mut drag = path.borrow_mut();
                                if event.dragging()
                                    && !drag.points.is_empty()
                                    && drag.points.len() < 8191
                                {
                                    drag.points.push(update(event.position));
                                    drag.clear_image(window, cx);
                                    drag.overlay =
                                        sketch.pixels(&drag.points).and_then(ToolWidget::texture);
                                    cx.notify();
                                }
                            },
                        ))
                    })
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(finish.clone()))
                    .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(finish))
                    .child(preview)
                    .when_some(overlay, |surface, layer| {
                        surface.child(gpui::img(layer).absolute().inset_0().size_full())
                    })
                    .child(tracker);
                return item.child(content.child(surface));
            }
            ToolWidget::None if matches!(row.kind, ToolKind::Image | ToolKind::Canvas) => {
                return item.child(content.child("无法显示图片"));
            }
            ToolWidget::None => {}
        }
        let content = content.when(!row.detail.is_empty(), |col| {
            if row.kind == ToolKind::Note {
                col.child(
                    Label::new(row.detail.clone())
                        .id(("note", index))
                        .selectable(true)
                        .text_sm(),
                )
            } else {
                col.child(div().text_sm().child(row.detail.clone()))
            }
        });
        if row.kind == ToolKind::Note {
            return item
                .p_3()
                .rounded(px(self.skin.metrics.radius.medium.into()))
                .bg(rgb(self.skin.colors.panel.0))
                .child(content);
        }
        let generation = page.generation;
        item.child(
            Button::new(("tool-action", index as u64))
                .accessibility_label(row.label.clone())
                .disabled(page.busy)
                .when(row.kind == ToolKind::Danger, |b| b.danger())
                .h_auto()
                .py_2()
                .child(content)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.handle(
                        Command(Action::ToolClick {
                            generation,
                            index: index as i32,
                        }),
                        window,
                        cx,
                    );
                })),
        )
    }
}
