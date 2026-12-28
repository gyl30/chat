use super::*;
use chat_ui_media::annotation::{Area, Brush, COLORS, Drag, History, Point, TOOLS, Tool};
use image::{DynamicImage, RgbaImage};
use std::io::Cursor;

#[derive(Clone)]
struct Editor {
    batch: Pictures,
    index: usize,
    source: Arc<RgbaImage>,
    history: History,
    tool: Tool,
    size: u8,
    color: usize,
    text: String,
}

struct Canvas {
    data: String,
    width: u32,
    height: u32,
}

impl Editor {
    fn brush(&self) -> Brush {
        Brush {
            tool: self.tool,
            size: self.size,
            color: COLORS[self.color].1,
        }
    }

    fn render(&self) -> RgbaImage {
        let mut output = (*self.source).clone();
        self.history.paint_all(&mut output);
        if self.history.selection().is_some() {
            return self.history.export(&output);
        }
        output
    }

    fn preview(&self) -> Result<Canvas, String> {
        let rendered = self.render();
        let (width, height) = rendered.dimensions();
        let preview = DynamicImage::ImageRgba8(rendered).thumbnail(width.min(480), height.min(320));
        let mut bytes = Cursor::new(Vec::new());
        preview
            .write_to(&mut bytes, image::ImageFormat::Png)
            .map_err(|_| "无法生成标注预览")?;
        Ok(Canvas {
            data: media::image_uri(&bytes.into_inner()),
            width: preview.width(),
            height: preview.height(),
        })
    }

    // 窗口发送预览像素。再次裁剪或继续绘制时，需要加回上一次裁剪的原图偏移。
    fn stroke(&mut self, points: Vec<[f32; 2]>, canvas: &Canvas) -> Result<(), &'static str> {
        if !sketch::valid_points(&points) {
            return Err("笔画无效，请重新绘制");
        }
        let area = self.history.selection().unwrap_or(Area {
            x: 0.,
            y: 0.,
            width: self.source.width() as f32,
            height: self.source.height() as f32,
        });
        let map = |[x, y]: [f32; 2]| {
            Point::from_xy(
                area.x + ((x / canvas.width as f32).clamp(0., 1.) * area.width).round(),
                area.y + ((y / canvas.height as f32).clamp(0., 1.) * area.height).round(),
            )
        };
        let mut drag = Drag::new(map(points[0]));
        for point in points.into_iter().skip(1) {
            drag.extend(map(point), self.tool);
        }
        self.history.commit(&drag, self.brush(), &self.text)
    }
}

impl Page {
    fn editor_button(
        &mut self,
        key: char,
        label: &str,
        detail: &str,
        click: impl Fn(&mut Chat, &[String]) + Send + Sync + 'static,
    ) {
        let index = self.row(ToolKind::Button, label, detail, Some(Arc::new(click)));
        let editing_text = self.view.rows.iter().any(|row| row.kind == ToolKind::Field);
        if !editing_text || key == 's' {
            self.view.rows[index].shortcut = Some(key);
        }
    }
}

impl Chat {
    pub(super) fn edit_picture(&mut self, batch: Pictures, index: usize) {
        self.media_task(
            false,
            move |_| async move {
                let image = &batch.items[index];
                let source = image::open(&image.path)
                    .map_err(|_| "无法读取暂存图片")?
                    .into_rgba8();
                if source.dimensions() != image.dimensions {
                    return Err("暂存图片已更改".into());
                }
                let editor = Editor {
                    batch,
                    index,
                    source: Arc::new(source),
                    history: History::default(),
                    tool: Tool::Select,
                    size: 1,
                    color: 0,
                    text: String::new(),
                };
                let canvas = editor.preview()?;
                Ok((editor, canvas))
            },
            |c, (editor, canvas)| c.editor_page(editor, Arc::new(canvas), false),
        );
    }

    fn refresh_canvas(&mut self, editor: Editor) {
        self.media_task(
            false,
            move |_| async move {
                let canvas = editor.preview()?;
                Ok((editor, canvas))
            },
            |c, (editor, canvas)| c.editor_page(editor, Arc::new(canvas), true),
        );
    }

    fn editor_page(&mut self, editor: Editor, canvas: Arc<Canvas>, replace: bool) {
        let tool = TOOLS
            .iter()
            .find(|(tool, _)| *tool == editor.tool)
            .unwrap()
            .1;
        let mut p = Page::new(format!("编辑图片 · {tool}"));
        let text = (editor.tool == Tool::Text)
            .then(|| p.field("标注文字，输入后点击图片放置", &editor.text));
        let width = editor
            .history
            .selection()
            .map_or(editor.source.width() as f32, |area| area.width);
        p.view.sketch = Some(Sketch::new(
            canvas.width,
            canvas.height,
            editor.brush(),
            width,
        ));
        p.row(
            ToolKind::Canvas,
            "拖动鼠标预览，松开应用",
            &canvas.data,
            None,
        );
        let current = Arc::new(editor);
        let editor = current.clone();
        let edited = move |fields: &[String]| {
            let mut next = (*editor).clone();
            if let Some(i) = text {
                next.text = fields[i].chars().take(512).collect();
            }
            next
        };
        let draw = edited.clone();
        let target = canvas.clone();
        p.stroke = Some(Arc::new(move |c, fields, points| {
            let mut next = draw(fields);
            match next.stroke(points, &target) {
                Ok(()) => c.refresh_canvas(next),
                Err(e) => c.tool_error(e),
            }
        }));
        let finish = edited.clone();
        p.button(
            "完成编辑",
            "返回图片预览，确认发送前不会上传",
            move |c, fields| {
                let editor = finish(fields);
                if editor.batch.room != c.state.active || !c.state.writable {
                    return c.tool_error("当前无法发言");
                }
                c.media_task(
                    false,
                    move |_| async move {
                        let picture = Picture::stage(editor.render(), (480, 320))?;
                        let mut batch = editor.batch;
                        batch.items[editor.index] = Arc::new(Preview::new(picture)?);
                        Ok(batch)
                    },
                    |c, batch| {
                        c.tools.history.pop();
                        c.preview_pictures(batch, true);
                    },
                );
            },
        );

        for (active, key, label, op) in [
            (
                current.history.can_undo(),
                'z',
                "撤销",
                History::undo as fn(&mut History) -> bool,
            ),
            (current.history.can_redo(), 'y', "重做", History::redo),
        ] {
            if active {
                let change = edited.clone();
                p.editor_button(key, label, "", move |c, fields| {
                    let mut next = change(fields);
                    op(&mut next.history);
                    c.refresh_canvas(next);
                });
            }
        }
        for (tool, label) in TOOLS {
            if tool == current.tool {
                continue;
            }
            let change = edited.clone();
            let canvas = canvas.clone();
            p.button(label, "", move |c, f| {
                let mut next = change(f);
                next.tool = tool;
                c.editor_page(next, canvas.clone(), true);
            });
        }
        if current.tool != Tool::Select {
            let change = edited.clone();
            let canvas = canvas.clone();
            p.button(
                format!("粗细 · {}", ["细", "中", "粗"][current.size as usize]),
                "点击切换",
                move |c, f| {
                    let mut next = change(f);
                    next.size = (next.size + 1) % 3;
                    c.editor_page(next, canvas.clone(), true);
                },
            );
        }
        if !matches!(current.tool, Tool::Select | Tool::Mosaic) {
            p.button(
                format!("颜色 · {}", COLORS[current.color].0),
                "点击切换",
                move |c, f| {
                    let mut next = edited(f);
                    next.color = (next.color + 1) % COLORS.len();
                    c.editor_page(next, canvas.clone(), true);
                },
            );
        }
        let copy = current.clone();
        p.editor_button(
            'c',
            "复制图片",
            "将编辑结果复制到剪贴板",
            move |c, _| {
                let copy = copy.clone();
                c.media_task(
                    false,
                    move |_| async move { Ok(copy.render()) },
                    |c, image| match c.clipboard.copy_image(image) {
                        Ok(()) => c.state.tools.title = "编辑图片 · 已复制".into(),
                        Err(reason) => c.tool_error(reason),
                    },
                );
            },
        );
        let ticket = Arc::new(());
        p.editor_button(
            's',
            "保存图片",
            "另存为 PNG 或 JPEG 文件",
            move |c, _| {
                let ticket = Arc::downgrade(&ticket);
                let save = current.clone();
                c.media_task(
                    false,
                    move |_| async move {
                        let name = chrono::Local::now()
                            .format("截图_%Y%m%d_%H%M%S.png")
                            .to_string();
                        chat_ui_media::annotation::save(save.render(), ticket, name).await
                    },
                    |c, saved| {
                        if saved {
                            c.state.tools.title = "编辑图片 · 已保存".into()
                        }
                    },
                );
            },
        );
        if replace {
            self.replace_tool(p)
        } else {
            self.show_tool(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn text_editing_keeps_save_but_leaves_copy_and_undo_to_the_field() {
        let mut page = Page::new("文字标注");
        page.field("文字", "");
        for key in ['c', 'z', 'y', 's'] {
            page.editor_button(key, "", "", |_, _| {});
            assert_eq!(page.view.shortcut(key).is_some(), key == 's');
        }
    }

    fn editor() -> Editor {
        let image = RgbaImage::from_fn(960, 480, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        let staged = Picture::stage(image.clone(), (480, 320)).unwrap();
        Editor {
            batch: Pictures {
                draft: None,
                room: 8,
                reply: 0,
                caption: String::new(),
                items: vec![Arc::new(Preview::new(staged).unwrap())],
            },
            index: 0,
            source: Arc::new(image),
            history: History::default(),
            tool: Tool::Select,
            color: 0,
            size: 1,
            text: String::new(),
        }
    }

    #[test]
    fn successive_crops_and_ink_use_original_pixel_coordinates() {
        let mut e = editor();
        let first = e.preview().unwrap();
        e.stroke(vec![[400., 200.], [80., 40.]], &first).unwrap();
        let crop = e.render();
        assert_eq!(crop.dimensions(), (640, 320));
        assert_eq!(crop[(0, 0)], e.source[(160, 80)]);
        let second = e.preview().unwrap();
        e.stroke(vec![[120., 60.], [600., 300.]], &second).unwrap();
        let smaller = e.render();
        assert_eq!(smaller.dimensions(), (480, 240));
        assert_eq!(smaller[(0, 0)], e.source[(320, 160)]);
        e.tool = Tool::Rectangle;
        e.stroke(vec![[40., 30.], [200., 90.]], &e.preview().unwrap())
            .unwrap();
        let marked = e.render();
        assert_eq!(marked[(100, 30)], Rgba(COLORS[0].1));
        assert_eq!(marked[(100, 50)], smaller[(100, 50)]);
        e.history.undo();
        assert_eq!(e.render(), smaller);
        e.history.redo();
        assert_eq!(e.render(), marked);
        e.history.undo();
        e.history.undo();
        assert_eq!(e.render(), crop);
        e.tool = Tool::Mosaic;
        e.stroke(vec![[30., 50.], [80., 90.]], &second).unwrap();
        assert!(!e.history.can_redo());
        assert_ne!(e.render(), crop);
    }

    #[test]
    fn invalid_strokes_cannot_modify_the_picture() {
        let mut e = editor();
        let canvas = e.preview().unwrap();
        for points in [
            vec![],
            vec![[1., 2.]],
            vec![[0., 0.], [f32::INFINITY, 1.]],
            vec![[0., 0.]; 8193],
        ] {
            assert!(e.stroke(points, &canvas).is_err());
        }
        assert!(!e.history.can_undo());
        assert_eq!(e.render(), *e.source);
    }
}
