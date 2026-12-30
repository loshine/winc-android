//! 用 Kitty 图形协议在终端中显示图标与圆角底板，只发送有变化的部分。
//!
//! 图标在文字上方；底板在文字下方，也会被有背景色的单元格挡住。

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use crate::ui::icon::Icon;
use crate::ui::theme::{self, Color};
use crate::util::round;

/// 询问是否支持图片的请求，支持时终端会应答。
pub const QUERY: &str = "\x1b_Gi=1,a=q,s=1,v=1,f=32;AAAAAA==\x1b\\";
/// 删除全部图片。
pub const CLEAR: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";
/// 协议规定的每段数据上限。
const CHUNK: usize = 4096;
/// 底板的最低层级。协议规定小于 -2³⁰ 的图片画在单元格的背景色下面。
const BOTTOM: i32 = -(1 << 30) - 100_000;
const BOXES_PER_LAYER: i32 = 100;
/// 单张图片的最大宽度。Winc 会缩小边长超过 1600 像素的图片，使边框模糊。
const MAX_WIDTH: i32 = 1024;
/// 行高对应的点数，用来估算一点等于多少像素。
const ROW_POINTS: f64 = 17.0;

/// 底板的样式，长度单位为点。`fill` 为 [`theme::DEFAULT`] 时不填充，`fallback` 是不能显示图片时单元格的背景色。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Style {
    pub fill: Color,
    pub border: Color,
    pub radius: i32,
    pub line: i32,
    pub fallback: Color,
}

/// 圆角矩形中的一块，长度单位为像素。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Part {
    style: Style,
    cell_height: i32,
    box_width: i32,
    box_height: i32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Image {
    Glyph { icon: Icon, size: i32, color: Color },
    Box(Part),
}

impl Image {
    fn width(&self) -> i32 {
        match self {
            Self::Glyph { size, .. } => *size,
            Self::Box(part) => part.width,
        }
    }

    fn height(&self) -> i32 {
        match self {
            Self::Glyph { size, .. } => *size,
            Self::Box(part) => part.height,
        }
    }

    /// 返回 RGBA 数据。
    fn render(&self) -> Vec<u8> {
        match self {
            Self::Glyph { icon, size, color } => icon.render(*size as u32, *color),
            Self::Box(part) => part.render(),
        }
    }
}

impl Part {
    fn render(&self) -> Vec<u8> {
        let Some(mut image) = Pixmap::new(self.width as u32, self.height as u32) else { return Vec::new() };
        let unit = f64::from(self.cell_height) / ROW_POINTS;
        let line = round(f64::from(self.style.line) * unit).max(1) as f32;
        if self.box_height as f32 <= line {
            // 只有边框那么高，就是一条横线。
            image.fill(color(self.style.border));
        } else {
            let radius = f64::from(self.style.radius) * unit - f64::from(line) / 2.0;
            if let Some(shape) = round_rect(line / 2.0, self.box_width as f32 - line, self.box_height as f32 - line, radius as f32) {
                let transform = Transform::from_translate(-self.left as f32, -self.top as f32);
                let mut paint = Paint { anti_alias: true, ..Paint::default() };
                if self.style.fill != theme::DEFAULT {
                    paint.set_color(color(self.style.fill));
                    image.fill_path(&shape, &paint, FillRule::Winding, transform, None);
                }
                paint.set_color(color(self.style.border));
                image.stroke_path(&shape, &paint, &Stroke { width: line, ..Stroke::default() }, transform, None);
            }
        }
        image
            .pixels()
            .iter()
            .flat_map(|pixel| {
                let c = pixel.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect()
    }
}

fn color(color: Color) -> tiny_skia::Color {
    let [_, red, green, blue] = color.to_be_bytes();
    tiny_skia::Color::from_rgba8(red, green, blue, 255)
}

/// 左上角在 `(start, start)` 的圆角矩形。
fn round_rect(start: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    /// 用三次曲线近似四分之一圆弧时，控制点到端点的距离与半径之比。
    const KAPPA: f32 = 0.552_284_8;
    let rx = radius.clamp(0.0, width / 2.0);
    let ry = radius.clamp(0.0, height / 2.0);
    let (kx, ky) = (rx * (1.0 - KAPPA), ry * (1.0 - KAPPA));
    let (left, top, right, bottom) = (start, start, start + width, start + height);
    let mut path = PathBuilder::new();
    path.move_to(left + rx, top);
    path.line_to(right - rx, top);
    path.cubic_to(right - kx, top, right, top + ky, right, top + ry);
    path.line_to(right, bottom - ry);
    path.cubic_to(right, bottom - ky, right - kx, bottom, right - rx, bottom);
    path.line_to(left + rx, bottom);
    path.cubic_to(left + kx, bottom, left, bottom - ky, left, bottom - ry);
    path.line_to(left, top + ry);
    path.cubic_to(left, top + ky, left + kx, top, left + rx, top);
    path.close();
    path.finish()
}

/// 要画的一处图片，坐标为像素。
#[derive(Clone, Copy)]
struct Drawing {
    image: Image,
    left: i32,
    top: i32,
    z: i32,
}

/// 终端中的一处图片。坐标为单元格，偏移为像素。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Placement {
    y: i32,
    x: i32,
    offset_x: i32,
    offset_y: i32,
    z: i32,
    image: Image,
}

#[derive(Default)]
pub struct Images {
    cell_width: i32,
    cell_height: i32,
    supported: bool,
    width: i32,
    height: i32,
    /// 每个单元格最后一次写入内容时，`above` 的长度。
    written: Vec<usize>,
    /// 在文字上方的图标与弹窗上下边框。
    above: Vec<Drawing>,
    /// 在文字下方的底板。
    boxes: Vec<Drawing>,
    layer: i32,
    boxes_in_layer: i32,
    shown: BTreeSet<Placement>,
    sent: HashMap<Image, u32>,
    last_id: u32,
}

impl Images {
    /// 设置单元格的像素大小。
    pub fn set_cell(&mut self, width: i32, height: i32) {
        self.cell_width = width;
        self.cell_height = height;
    }

    pub fn set_supported(&mut self) {
        self.supported = true;
    }

    pub fn available(&self) -> bool {
        self.supported && self.cell_width > 0 && self.cell_height > 0
    }

    /// 与给定行数同样长的列数。
    pub fn columns(&self, rows: f64) -> f64 {
        if self.available() { rows * f64::from(self.cell_height) / f64::from(self.cell_width) } else { 2.0 * rows }
    }

    pub fn begin(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
        self.written.clear();
        self.written.resize((width * height) as usize, 0);
        self.above.clear();
        self.boxes.clear();
        self.layer = 0;
        self.boxes_in_layer = 0;
    }

    /// 之后的底板盖在此前所有底板之上。
    pub fn next_layer(&mut self) {
        self.layer += 1;
        self.boxes_in_layer = 0;
    }

    fn pixels_x(&self, columns: f64) -> f64 {
        columns * f64::from(self.cell_width)
    }

    fn pixels_y(&self, rows: f64) -> f64 {
        rows * f64::from(self.cell_height)
    }

    /// 在给定区域正中放一个图标，区域以单元格为单位，`scale` 是边长与行高之比。
    #[expect(clippy::too_many_arguments, reason = "前四个是区域")]
    pub fn glyph(&mut self, x: f64, y: f64, w: f64, h: f64, icon: Icon, color: Color, scale: f64) {
        let size = round(self.pixels_y(scale).min(self.pixels_x(w)));
        let left = round(self.pixels_x(x + w / 2.0) - f64::from(size) / 2.0);
        let top = round(self.pixels_y(y + h / 2.0) - f64::from(size) / 2.0);
        self.above.push(Drawing { image: Image::Glyph { icon, size, color }, left, top, z: 1 });
    }

    /// 在文字下方画圆角底板。
    pub fn plate(&mut self, x: f64, y: f64, w: f64, h: f64, style: Style) {
        let z = BOTTOM + self.layer * BOXES_PER_LAYER + self.boxes_in_layer.min(BOXES_PER_LAYER - 1);
        self.boxes_in_layer += 1;
        let part = Part {
            style,
            cell_height: self.cell_height,
            box_width: round(self.pixels_x(w)),
            box_height: round(self.pixels_y(h)),
            left: 0,
            top: 0,
            width: round(self.pixels_x(w)),
            height: round(self.pixels_y(h)),
        };
        let (left, top) = (round(self.pixels_x(x)), round(self.pixels_y(y)));
        split(&mut self.boxes, part, left, top, z);
    }

    /// 画弹窗的外框，中间由调用者填充。
    ///
    /// 上下边框位于首行与末行的中间，画在文字上方，因此这两行在框外的一半仍显示原来的内容。
    pub fn frame(&mut self, x: i32, y: i32, columns: i32, rows: i32, style: Style) {
        let outside = self.cell_height / 2;
        let inside = self.cell_height - outside;
        let left = x * self.cell_width;
        let top = y * self.cell_height + outside;
        let box_width = columns * self.cell_width;
        let middle = (rows - 2) * self.cell_height;
        let whole = Part {
            style,
            cell_height: self.cell_height,
            box_width,
            box_height: (rows - 1) * self.cell_height,
            left: 0,
            top: 0,
            width: box_width,
            height: inside,
        };
        let side = Part { top: inside, width: self.cell_width, height: middle, ..whole };
        let z = BOTTOM + self.layer * BOXES_PER_LAYER;
        split(&mut self.boxes, side, left, top, z);
        split(&mut self.boxes, Part { left: box_width - self.cell_width, ..side }, left, top, z);
        split(&mut self.above, whole, left, top, 2 + self.layer);
        split(&mut self.above, Part { top: inside + middle, height: outside, ..whole }, left, top, 2 + self.layer);
    }

    /// 画粗细为一点的横线，中心在 `y`。
    pub fn line(&mut self, x: f64, y: f64, w: f64, color: Color) {
        let height = f64::from(self.cell_height);
        let thickness = f64::from(round(height / ROW_POINTS).max(1)) / height;
        let style = Style { fill: theme::DEFAULT, border: color, radius: 0, line: 1, fallback: theme::DEFAULT };
        self.plate(x, y - thickness / 2.0, w, thickness, style);
    }

    fn place(&self, d: &Drawing) -> Placement {
        Placement {
            y: d.top / self.cell_height,
            x: d.left / self.cell_width,
            offset_x: d.left % self.cell_width,
            offset_y: d.top % self.cell_height,
            z: d.z,
            image: d.image,
        }
    }

    /// 单元格写入了内容，此前画在这里的图标与边框不再显示。
    pub fn written(&mut self, cell: usize) {
        self.written[cell] = self.above.len();
    }

    fn is_covered(&self, index: usize, column: i32) -> bool {
        let d = &self.above[index];
        let bottom = ((d.top + d.image.height() - 1) / self.cell_height).min(self.height - 1);
        (d.top / self.cell_height..=bottom).any(|row| self.written[(row * self.width + column) as usize] > index)
    }

    /// 加入文字上方的图片中未被覆盖的部分。图标只要被盖住一部分就整个去掉。
    fn add_visible(&self, index: usize, to: &mut BTreeSet<Placement>) {
        let d = &self.above[index];
        let right = d.left + d.image.width();
        let last = ((right - 1) / self.cell_width).min(self.width - 1);
        let mut covered = (d.left / self.cell_width..=last).filter(|&column| self.is_covered(index, column));
        let Image::Box(part) = d.image else {
            if covered.next().is_none() {
                to.insert(self.place(d));
            }
            return;
        };
        let mut add = |from: i32, right: i32| {
            if from < right {
                let slice = Part { left: part.left + from - d.left, width: right - from, ..part };
                to.insert(self.place(&Drawing { image: Image::Box(slice), left: from, ..*d }));
            }
        };
        let mut from = d.left;
        for column in covered {
            add(from, column * self.cell_width);
            from = (column + 1) * self.cell_width;
        }
        add(from, right);
    }

    /// 清屏后，终端已丢弃原有的图片。
    pub fn reset(&mut self) {
        self.shown.clear();
        self.sent.clear();
    }

    pub fn render(&mut self, out: &mut String) {
        let mut now: BTreeSet<_> = self.boxes.iter().map(|d| self.place(d)).collect();
        for index in 0..self.above.len() {
            self.add_visible(index, &mut now);
        }
        let used: HashSet<_> = now.iter().map(|p| p.image).collect();
        let is_free = |image: &Image| matches!(image, Image::Box(_)) && !used.contains(image);
        for p in self.shown.difference(&now) {
            // 底板随窗口与弹窗大小变化，不再使用时连同数据一起删除；图标种类有限，留着重复使用。
            let kind = if is_free(&p.image) { 'I' } else { 'i' };
            let _ = write!(out, "\x1b_Ga=d,d={kind},i={},p={},q=2\x1b\\", self.sent[&p.image], self.id(p));
        }
        self.sent.retain(|image, _| !is_free(image));
        for p in now.difference(&self.shown) {
            let image = *self.sent.entry(p.image).or_insert_with(|| {
                self.last_id += 1;
                send(out, self.last_id, &p.image);
                self.last_id
            });
            let _ = write!(
                out,
                "\x1b[{};{}H\x1b_Ga=p,i={image},p={},X={},Y={},z={},C=1,q=2\x1b\\",
                p.y + 1,
                p.x + 1,
                self.id(p),
                p.offset_x,
                p.offset_y,
                p.z
            );
        }
        self.shown = now;
    }

    fn id(&self, p: &Placement) -> i32 {
        p.y * self.width + p.x + 1
    }
}

/// 过宽的部分分成几张图片。`left` 与 `top` 是整个矩形的位置。
fn split(to: &mut Vec<Drawing>, part: Part, left: i32, top: i32, z: i32) {
    for from in (0..part.width).step_by(MAX_WIDTH as usize) {
        let piece = Part { left: part.left + from, width: MAX_WIDTH.min(part.width - from), ..part };
        to.push(Drawing { image: Image::Box(piece), left: left + piece.left, top: top + piece.top, z });
    }
}

fn send(out: &mut String, id: u32, image: &Image) {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    // 写入内存不会失败。
    let _ = encoder.write_all(&image.render());
    let data = BASE64_STANDARD.encode(encoder.finish().unwrap_or_default());
    let mut chunks = data.as_bytes().chunks(CHUNK).peekable();
    let mut head = format!("a=t,f=32,o=z,i={id},s={},v={},", image.width(), image.height());
    while let Some(chunk) = chunks.next() {
        let more = u8::from(chunks.peek().is_some());
        let _ = write!(out, "\x1b_G{head}q=2,m={more};{}\x1b\\", String::from_utf8_lossy(chunk));
        head.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLE: Style = Style { fill: 0x102030, border: 0x405060, radius: 4, line: 1, fallback: theme::DEFAULT };

    fn frame(images: &mut Images, draw: impl FnOnce(&mut Images)) -> String {
        images.begin(300, 40);
        draw(images);
        let mut out = String::new();
        images.render(&mut out);
        out
    }

    fn supported() -> Images {
        let mut images = Images::default();
        assert!(!images.available());
        images.set_supported();
        images.set_cell(8, 16);
        assert!(images.available());
        images
    }

    #[test]
    fn sends_only_changes() {
        let mut images = supported();
        let two = |images: &mut Images| {
            images.glyph(0.0, 0.0, 3.0, 2.0, Icon::Clear, 0, 1.0);
            images.glyph(4.0, 0.0, 3.0, 1.0, Icon::Clear, 0, 1.0);
        };
        let first = frame(&mut images, two);
        assert_eq!((first.matches("a=t,").count(), first.matches("a=p,").count()), (1, 2));
        assert_eq!(frame(&mut images, two), "");
        let covered = frame(&mut images, |images| {
            two(images);
            images.written(301);
        });
        assert!(covered.contains("a=d,d=i,i=1,p=") && !covered.contains("a=p,"));
    }

    #[test]
    fn draws_plates_and_lines() {
        let mut images = supported();
        let wide = frame(&mut images, |images| {
            images.plate(1.0, 0.25, 250.0, 1.5, STYLE);
            images.written(301);
        });
        assert_eq!(wide.matches("a=t,").count(), 2);
        assert!(wide.contains(",z=-10"));
        // 不再使用的底板连同数据删除。
        let resized = frame(&mut images, |images| images.plate(1.0, 0.25, 200.0, 1.5, STYLE));
        assert_eq!(resized.matches("a=d,d=I,").count(), 2);
        // 横线至少有一个像素粗。
        assert!(frame(&mut images, |images| images.line(1.0, 5.5, 3.0, 0x405060)).contains(",s=24,v=1,"));
    }

    #[test]
    fn cuts_covered_frame() {
        let mut images = supported();
        let popup = |images: &mut Images| {
            images.next_layer();
            images.frame(1, 1, 20, 10, STYLE);
        };
        assert_eq!(frame(&mut images, popup).matches("a=p,").count(), 4);
        let cut = frame(&mut images, |images| {
            popup(images);
            images.written(10 * 300 + 5);
        });
        // 只替换被盖住的一边，分成两段。
        assert_eq!((cut.matches("a=p,").count(), cut.matches("a=d,").count()), (2, 1));
    }
}
