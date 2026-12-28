use super::{
    CaptureAction, Tool,
    annotation::{Brush, COLORS, Drag, History, Point, TOOLS},
    handle,
};
use ::image::{ImageBuffer, Rgba, RgbaImage};
use iced::{
    Center, Color, Element, Fill, Rectangle, Size,
    widget::{button, canvas, column, image, image::Handle, row, space, stack, text, text_input},
};

fn palette() -> [Color; 8] {
    COLORS.map(|(_, [r, g, b, _])| Color::from_rgb8(r, g, b))
}

pub(super) struct Editor {
    source: Handle,
    preview: Handle,
    history: History,
    pub drag: Option<Drag>,
    pub tool: Tool,
    pub color: Color,
    size: u8,
    caption: String,
    pub saving: bool,
    pub error: Option<&'static str>,
}

fn pixels(handle: &Handle) -> ImageBuffer<Rgba<u8>, iced::advanced::graphics::core::Bytes> {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = handle
    else {
        unreachable!()
    };
    ImageBuffer::from_raw(*width, *height, pixels.clone()).expect("captured RGBA image")
}

impl Editor {
    pub fn new(source: Handle) -> Self {
        Self {
            preview: source.clone(),
            source,
            history: History::default(),
            drag: None,
            tool: Tool::Select,
            color: palette()[0],
            size: 1,
            caption: String::new(),
            saving: false,
            error: None,
        }
    }

    pub fn dimensions(&self) -> Size {
        let (width, height) = pixels(&self.source).dimensions();
        Size::new(width as f32, height as f32)
    }

    pub fn brush(&self) -> Brush {
        Brush {
            tool: self.tool,
            color: self.color.into_rgba8(),
            size: self.size,
        }
    }

    pub fn selection(&self) -> Rectangle {
        let area = if self.tool == Tool::Select
            && let Some(drag) = &self.drag
        {
            Some(drag.area())
        } else {
            self.history.selection()
        };
        area.map(|a| Rectangle {
            x: a.x,
            y: a.y,
            width: a.width,
            height: a.height,
        })
        .unwrap_or_else(|| Rectangle::with_size(self.dimensions()))
    }

    pub fn export(&self) -> RgbaImage {
        self.history.export(&pixels(&self.preview))
    }

    fn render(&mut self, replay: bool) {
        let source = pixels(if replay { &self.source } else { &self.preview });
        let (width, height) = source.dimensions();
        let mut image = RgbaImage::from_raw(width, height, source.as_raw().to_vec()).unwrap();
        if replay {
            self.history.paint_all(&mut image);
        } else {
            self.history.paint_last(&mut image);
        }
        self.preview = handle(image);
    }

    fn commit(&mut self, drag: Drag) {
        match self.history.commit(&drag, self.brush(), &self.caption) {
            Err(error) => self.error = Some(error),
            Ok(()) if self.tool != Tool::Select => self.render(false),
            _ => {}
        }
    }

    pub fn update(&mut self, action: CaptureAction) {
        use CaptureAction::*;
        self.error = None;
        match action {
            Tool(tool) => {
                self.drag = None;
                self.tool = tool;
            }
            Width(width) => self.size = width,
            Color(color) => self.color = color,
            Text(text) => self.caption = text.chars().take(512).collect(),
            Start(p) => {
                let drag = Drag::new(Point::from_xy(p.x, p.y));
                if self.tool == super::Tool::Text {
                    self.commit(drag)
                } else {
                    self.drag = Some(drag)
                }
            }
            Move(p) => {
                if let Some(drag) = &mut self.drag {
                    drag.extend(Point::from_xy(p.x, p.y), self.tool);
                }
            }
            End => {
                if let Some(drag) = self.drag.take() {
                    self.commit(drag);
                }
            }
            Undo if self.history.undo() => self.render(true),
            Redo if self.history.redo() => self.render(false),
            _ => {}
        }
    }

    pub fn view(&self) -> Element<'_, CaptureAction> {
        let mut tools = row![].align_y(Center).spacing(3);
        for (tool, label) in TOOLS {
            let mut item = button(text(label).size(14)).on_press(CaptureAction::Tool(tool));
            if tool != self.tool {
                item = item.style(button::subtle);
            }
            tools = tools.push(item);
        }
        let area = self.selection();
        let mut options = row![text(format!("{} × {}", area.width, area.height)).size(14)]
            .align_y(Center)
            .spacing(4);
        if self.tool == Tool::Select {
            options = options.push(text("拖动鼠标框选截图范围").size(14));
        } else {
            for (size, name) in ["细", "中", "粗"].into_iter().enumerate() {
                let mut item =
                    button(text(name).size(13)).on_press(CaptureAction::Width(size as u8));
                if size as u8 != self.size {
                    item = item.style(button::subtle);
                }
                options = options.push(item);
            }
            if self.tool != Tool::Mosaic {
                for color in palette() {
                    let mut item = button(text("●").size(17).color(color))
                        .padding([2, 5])
                        .on_press(CaptureAction::Color(color));
                    if color != self.color {
                        item = item.style(button::secondary);
                    }
                    options = options.push(item);
                }
            }
            if self.tool == Tool::Text {
                options = options.push(
                    text_input("输入后点击图片放置", &self.caption)
                        .size(14)
                        .width(210)
                        .on_input(CaptureAction::Text),
                );
            }
        }
        if let Some(error) = self.error {
            options = options.push(text(error).size(13).color(palette()[0]));
        }
        let toolbar = tools
            .push(
                button("撤销")
                    .style(button::subtle)
                    .on_press_maybe(self.history.can_undo().then_some(CaptureAction::Undo)),
            )
            .push(
                button("重做")
                    .style(button::subtle)
                    .on_press_maybe(self.history.can_redo().then_some(CaptureAction::Redo)),
            )
            .push(space::horizontal())
            .push(
                button("保存")
                    .style(button::subtle)
                    .on_press(CaptureAction::Save),
            )
            .push(
                button("复制")
                    .style(button::subtle)
                    .on_press(CaptureAction::Copy),
            )
            .push(
                button("取消")
                    .style(button::subtle)
                    .on_press(CaptureAction::Cancel),
            )
            .push(button("完成").on_press(CaptureAction::Finish));
        column![
            stack![
                image(self.preview.clone()).width(Fill).height(Fill),
                canvas(self).width(Fill).height(Fill)
            ],
            toolbar,
            options.height(34)
        ]
        .spacing(6)
        .padding(10)
        .into()
    }
}
