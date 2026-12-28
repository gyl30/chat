use gpui::{
    Bounds, HitboxBehavior, Hsla, SharedString, StyledText, canvas, div, fill, point, prelude::*,
};
use gpui_base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};

pub(super) fn selectable(
    id: u64,
    body: SharedString,
    text: StyledText,
    links: Vec<(std::ops::Range<usize>, usize)>,
    color: Hsla,
    review: impl Fn(&usize, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let layout = text.layout().clone();
    let links = std::rc::Rc::new(links);
    let link_at = move |position| {
        let offset = layout.index_for_position(position).ok()?;
        links
            .iter()
            .find(|(range, _)| range.contains(&offset))
            .map(|(_, index)| *index)
    };
    let click = link_at.clone();
    let layout = text.layout().clone();
    let selection = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            if link_at(window.mouse_position()).is_some() {
                window.set_cursor_style(gpui::CursorStyle::PointingHand, &hitbox);
            }
            let state = window.use_keyed_state(("rich-selection", id), cx, |window, cx| {
                let handle = TextSelectionHandle::new(body.clone(), cx);
                let subscription = handle.refresh_window_on_change(window, cx);
                (handle, subscription)
            });
            let handle = state.read(cx).0.clone();
            let registration = TextSelectionRegistration::new(hitbox, bounds)
                .with_text_bounds(vec![bounds])
                .with_rendered_element(&handle, window, cx)
                .in_paint_order();
            handle.register(registration, window, cx);
            let run = TextSelectionRun::new(body, layout.clone(), bounds);
            let selection = handle.update_runs(&[run], cx);
            for range in selection.ranges().iter().flatten() {
                let (Some(start), Some(end)) = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                ) else {
                    continue;
                };
                let line = layout.line_height();
                if start.y == end.y {
                    window.paint_quad(fill(
                        Bounds::from_corners(start, point(end.x, end.y + line)),
                        color,
                    ));
                    continue;
                }
                window.paint_quad(fill(
                    Bounds::from_corners(start, point(bounds.right(), start.y + line)),
                    color,
                ));
                if start.y + line < end.y {
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(bounds.left(), start.y + line),
                            point(bounds.right(), end.y),
                        ),
                        color,
                    ));
                }
                window.paint_quad(fill(
                    Bounds::from_corners(point(bounds.left(), end.y), point(end.x, end.y + line)),
                    color,
                ));
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full();
    div()
        .relative()
        .min_w_0()
        .id(("message-body", id))
        .on_click(move |event, window, cx| {
            if !event.standard_click() {
                return;
            }
            if let gpui::ClickEvent::Mouse(mouse) = event
                && (mouse.down.position - mouse.up.position).magnitude() > 3.0
            {
                return;
            }
            if let Some(index) = click(event.position()) {
                review(&index, window, cx);
            }
        })
        .child(selection)
        .child(text)
}
