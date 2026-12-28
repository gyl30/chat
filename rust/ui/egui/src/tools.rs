use chat_ui_core::{Action, ToolKind, ToolPage, ToolRow, theme::Theme};
use eframe::egui::{self, Button, FontId, ScrollArea, TextEdit, TextFormat, Ui, text::LayoutJob};
use std::collections::HashMap;

use super::{color, surface};

#[derive(Default)]
pub(super) struct Tools {
    generation: Option<i32>,
    fields: Vec<String>,
    images: HashMap<usize, egui::TextureHandle>,
    points: Vec<[f32; 2]>,
    overlay: Option<egui::TextureHandle>,
}

impl Tools {
    pub(super) fn show(&mut self, ui: &mut Ui, page: &ToolPage, theme: &Theme) -> Vec<Action> {
        let generation = page.generation;
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.images.clear();
            self.points.clear();
            self.overlay = None;
            self.fields = page
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| match row.kind {
                    ToolKind::Field | ToolKind::Text | ToolKind::Secret => row.detail.clone(),
                    ToolKind::Image | ToolKind::Canvas => {
                        if let Some((w, h, rgba)) = chat_ui_core::image_pixels(&row.detail) {
                            let pixels = egui::ColorImage::from_rgba_unmultiplied(
                                [w as usize, h as usize],
                                &rgba,
                            );
                            let texture =
                                ui.ctx()
                                    .load_texture("tool-preview", pixels, Default::default());
                            self.images.insert(i, texture);
                        }
                        String::new()
                    }
                    _ => String::new(),
                })
                .collect();
        }
        let mut edits = Vec::new();
        let mut command = ui.input(|input| {
            if input.key_pressed(egui::Key::Escape) {
                return Some(Action::ToolBack { generation });
            }
            input.events.iter().find_map(|event| {
                let key = match event {
                    egui::Event::Copy => 'c',
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.matches_exact(egui::Modifiers::CTRL) => match key {
                        egui::Key::Z => 'z',
                        egui::Key::Y => 'y',
                        egui::Key::C => 'c',
                        egui::Key::S => 's',
                        _ => return None,
                    },
                    _ => return None,
                };
                page.shortcut(key)
                    .map(|index| Action::ToolClick { generation, index })
            })
        });
        egui::CentralPanel::default()
            .frame(surface(theme.colors.canvas, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("返回").clicked() {
                        command = Some(Action::ToolBack { generation });
                    }
                    ui.heading(&page.title);
                    if page.busy {
                        ui.spinner();
                        ui.label("处理中…");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("关闭").clicked() {
                            command = Some(Action::ToolClose { generation });
                        }
                    });
                });
                if !page.error.is_empty() {
                    ui.colored_label(color(theme.colors.danger), &page.error);
                }
                ScrollArea::vertical()
                    .id_salt(("tools", generation))
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!page.busy, |ui| {
                            for (i, row) in page.rows.iter().enumerate() {
                                let index = i as i32;
                                match row.kind {
                                    ToolKind::Field | ToolKind::Text | ToolKind::Secret => {
                                        ui.label(&row.label);
                                        let field = &mut self.fields[i];
                                        let edit = if row.kind == ToolKind::Text {
                                            TextEdit::multiline(field).desired_rows(5)
                                        } else {
                                            TextEdit::singleline(field)
                                        };
                                        let edit = edit
                                            .id_salt(("field", generation, index))
                                            .password(row.kind == ToolKind::Secret)
                                            .desired_width(f32::INFINITY);
                                        if ui.add(edit).changed() {
                                            edits.push(Action::ToolInput {
                                                generation,
                                                index,
                                                text: field.clone(),
                                            });
                                        }
                                    }
                                    ToolKind::Note => {
                                        ui.label(caption(row, theme));
                                    }
                                    ToolKind::Image | ToolKind::Canvas => {
                                        ui.label(&row.label);
                                        if let Some(image) = self.images.get(&i) {
                                            if row.kind == ToolKind::Image {
                                                ui.image((image.id(), image.size_vec2()));
                                            } else if let Some(action) = canvas(
                                                ui,
                                                image,
                                                &mut self.points,
                                                &mut self.overlay,
                                                page,
                                            ) {
                                                command = Some(action);
                                            }
                                        } else {
                                            ui.label("无法显示图片");
                                        }
                                    }
                                    ToolKind::Button | ToolKind::Danger => {
                                        let action = Button::new(caption(row, theme))
                                            .min_size(egui::vec2(ui.available_width(), 38.))
                                            .wrap();
                                        if ui.add(action).clicked() {
                                            command = Some(Action::ToolClick { generation, index });
                                        }
                                    }
                                }
                            }
                        });
                    });
            });
        edits.extend(command);
        edits
    }
}

fn caption(row: &ToolRow, theme: &Theme) -> LayoutJob {
    let c = &theme.colors;
    let font = &theme.metrics.font;
    let ink = match row.kind {
        ToolKind::Danger => c.danger,
        ToolKind::Button => c.link,
        _ => c.text,
    };
    let mut text = LayoutJob::simple_format(
        row.label.clone(),
        TextFormat::simple(FontId::proportional(font.body.into()), color(ink)),
    );
    if !row.detail.is_empty() {
        text.append(
            &format!("\n{}", row.detail),
            0.,
            TextFormat::simple(
                FontId::proportional(font.meta.into()),
                color(c.text_secondary),
            ),
        );
    }
    text
}

fn canvas(
    ui: &mut Ui,
    image: &egui::TextureHandle,
    points: &mut Vec<[f32; 2]>,
    overlay: &mut Option<egui::TextureHandle>,
    page: &ToolPage,
) -> Option<Action> {
    let generation = page.generation;
    let size = image.size_vec2();
    let response =
        ui.add(egui::Image::new((image.id(), size)).sense(egui::Sense::click_and_drag()));
    let sample = |pos: egui::Pos2| {
        let p = (pos - response.rect.min) * size / response.rect.size();
        [p.x, p.y]
    };
    if page.sketch.is_none() && response.hovered() {
        let zoom = ui.input_mut(|input| {
            input.smooth_scroll_delta.y = 0.;
            input.events.iter().rev().find_map(|event| match event {
                egui::Event::MouseWheel { delta, .. } if delta.y != 0. => Some(delta.y > 0.),
                _ => None,
            })
        });
        if let Some(zoom_in) = zoom {
            return Some(Action::ToolZoom {
                generation,
                zoom_in,
            });
        }
    }
    if response.hovered() || response.dragged() {
        ui.ctx()
            .set_cursor_icon(match (page.sketch, response.dragged()) {
                (Some(_), _) => egui::CursorIcon::Crosshair,
                (None, true) => egui::CursorIcon::Grabbing,
                (None, false) => egui::CursorIcon::Grab,
            });
    }
    if response.clicked() && page.sketch.is_some() {
        return Some(Action::ToolStroke {
            generation,
            points: vec![sample(response.interact_pointer_pos()?)],
        });
    }
    if response.drag_started() {
        *points = vec![sample(ui.input(|i| i.pointer.press_origin())?)];
    }
    if let Some(sketch) = page.sketch
        && response.dragged()
        && points.len() < 8191
    {
        let point = sample(response.interact_pointer_pos()?);
        if points.last() != Some(&point) {
            points.push(point);
            *overlay = sketch.pixels(points).map(|(w, h, rgba)| {
                let pixels =
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                ui.ctx().load_texture("stroke", pixels, Default::default())
            });
        }
    }
    if let Some(layer) = overlay.as_ref().filter(|_| response.dragged()) {
        egui::Image::new((layer.id(), size)).paint_at(ui, response.rect);
    }
    if response.drag_stopped() && !points.is_empty() {
        *overlay = None;
        points.push(sample(ui.input(|i| i.pointer.latest_pos())?));
        return Some(Action::ToolStroke {
            generation,
            points: std::mem::take(points),
        });
    }
    None
}
