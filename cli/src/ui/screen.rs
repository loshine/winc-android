//! 字符画面。每次重绘后与上次比较，只输出有变化的部分。

use std::fmt::Write;

use crate::ui::icon::Icon;
use crate::ui::images::{self, Images, Style};
use crate::ui::theme::{self, Color};
use crate::ui::width;
use crate::util::round;

/// 图标边长与行高之比。
const ICON_SCALE: f64 = 0.92;
/// 一个单元格中附加符号的最大字节数。
const MAX_MARKS: usize = 32;

pub const BOLD: u8 = 1;
pub const UNDERLINE: u8 = 2;

/// 宽字符第二格中的内容。
const TAIL: char = '\0';

#[derive(Clone, PartialEq)]
struct Cell {
    text: char,
    /// 叠加在字符上的附加符号。
    marks: Option<String>,
    fore: Color,
    back: Color,
    style: u8,
}

const BLANK: Cell = Cell { text: ' ', marks: None, fore: theme::DEFAULT, back: theme::DEFAULT, style: 0 };

#[derive(Default)]
pub struct Screen {
    pub width: i32,
    pub height: i32,
    next: Vec<Cell>,
    shown: Vec<Cell>,
    invalid: bool,
    cursor: Option<(i32, i32)>,
    pub images: Images,
    clip_right: i32,
    clip_top: i32,
    clip_bottom: i32,
}

impl Screen {
    pub fn resize(&mut self, width: i32, height: i32) {
        self.width = width;
        self.height = height;
        self.invalid = true;
        self.unclip();
    }

    /// 清空下一帧。
    pub fn begin(&mut self) {
        self.next.clear();
        self.next.resize((self.width * self.height) as usize, BLANK);
        self.cursor = None;
        self.images.begin(self.width, self.height);
        self.unclip();
    }

    /// 之后的文字不画到该列及其右侧。
    pub fn clip(&mut self, right: i32) {
        self.clip_right = right.min(self.width);
    }

    /// 之后的内容只画在 `[top, bottom)` 行内。
    pub fn clip_rows(&mut self, top: i32, bottom: i32) {
        self.clip_top = top.max(0);
        self.clip_bottom = bottom.min(self.height);
    }

    pub fn unclip(&mut self) {
        self.clip(self.width);
        self.clip_rows(0, self.height);
    }

    pub fn set_cursor(&mut self, x: i32, y: i32) {
        if (0..self.width).contains(&x) && (self.clip_top..self.clip_bottom).contains(&y) {
            self.cursor = Some((x, y));
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, back: Color) {
        for row in y.max(self.clip_top)..(y + h).min(self.clip_bottom) {
            for column in x.max(0)..(x + w).min(self.width) {
                self.set(column, row, Cell { back, ..BLANK });
            }
        }
    }

    fn set(&mut self, x: i32, y: i32, cell: Cell) {
        let i = (y * self.width + x) as usize;
        self.images.written(i);
        // 覆盖宽字符的一半时，另一半换成空格。
        if self.next[i].text == TAIL && x > 0 {
            self.next[i - 1].text = ' ';
            self.next[i - 1].marks = None;
        }
        if x + 1 < self.width && self.next[i + 1].text == TAIL {
            self.next[i + 1].text = ' ';
        }
        self.next[i] = cell;
    }

    /// 画一个字符，返回占用的列数。背景为 [`theme::DEFAULT`] 时使用终端背景。
    pub fn put_char(&mut self, x: i32, y: i32, c: char, fore: Color, back: Color, style: u8) -> i32 {
        let w = width::of_char(c);
        if y < self.clip_top || y >= self.clip_bottom {
            return w;
        }
        let Some(text) = width::printable(c) else { return w };
        if w == 0 {
            if x > 0 && x <= self.clip_right {
                let mut i = (y * self.width + x - 1) as usize;
                if self.next[i].text == TAIL && x > 1 {
                    i -= 1;
                }
                let marks = self.next[i].marks.get_or_insert_default();
                if marks.len() < MAX_MARKS {
                    marks.push(text);
                }
            }
            return 0;
        }
        let cell = |text| Cell { text, marks: None, fore, back, style };
        if x < 0 || x + w > self.clip_right {
            for column in x.max(0)..(x + w).min(self.clip_right) {
                self.set(column, y, cell(' '));
            }
            return w;
        }
        self.set(x, y, cell(text));
        if w == 2 {
            self.set(x + 1, y, cell(' '));
            self.next[(y * self.width + x + 1) as usize].text = TAIL;
        }
        w
    }

    /// 画一段文字，返回结束的列。
    pub fn put_styled(&mut self, x: i32, y: i32, text: &str, fore: Color, back: Color, style: u8) -> i32 {
        text.chars().fold(x, |x, c| x + self.put_char(x, y, if c == '\t' { ' ' } else { c }, fore, back, style))
    }

    pub fn put(&mut self, x: i32, y: i32, text: &str, fore: Color, back: Color) -> i32 {
        self.put_styled(x, y, text, fore, back, 0)
    }

    /// 能否在给定区域画图片。图片不能只显示一部分，因此区域必须完整可见。
    fn fits(&self, x: f64, y: f64, w: f64, h: f64) -> bool {
        self.images.available()
            && x >= 0.0
            && y >= f64::from(self.clip_top)
            && x + w <= f64::from(self.clip_right)
            && y + h <= f64::from(self.clip_bottom)
    }

    /// 在给定区域正中画图标，不能显示图片时改画文字。
    #[expect(clippy::too_many_arguments, reason = "前四个是区域")]
    pub fn icon(&mut self, x: f64, y: f64, w: f64, h: f64, icon: Icon, fore: Color, back: Color) {
        if !self.images.available() {
            let left = x + (w - f64::from(width::of(icon.glyph()))) / 2.0;
            self.put(left as i32, (y + (h - 1.0) / 2.0) as i32, icon.glyph(), fore, back);
        } else if self.fits(x, y, w, h) {
            self.images.glyph(x, y, w, h, icon, fore, ICON_SCALE);
        }
    }

    /// 在一行中占三列的区域里画图标。
    pub fn small_icon(&mut self, x: i32, y: i32, icon: Icon, fore: Color, back: Color) {
        self.icon(f64::from(x), f64::from(y), 3.0, 1.0, icon, fore, back);
    }

    /// 只画圆角底板，不改动单元格。返回是否已画，没有画时由调用者改变文字的背景色。
    pub fn plate(&mut self, x: f64, y: f64, w: f64, h: f64, style: Style) -> bool {
        let fits = self.fits(x, y, w, h);
        if fits {
            self.images.plate(x, y, w, h, style);
        }
        fits
    }

    /// 画圆角底板并清空其上的单元格，返回文字应使用的背景色。
    pub fn panel(&mut self, x: f64, y: f64, w: f64, h: f64, style: Style) -> Color {
        let back = if self.plate(x, y, w, h, style) { theme::DEFAULT } else { style.fallback };
        let left = round(x);
        let top = round(y);
        self.fill(left, top, round(x + w) - left, (round(y + h) - top).max(1), back);
        back
    }

    /// 在一行中画圆角底板。
    pub fn row_panel(&mut self, x: i32, y: i32, width: i32, style: Style) -> Color {
        self.panel(f64::from(x), f64::from(y), f64::from(width), 1.0, style)
    }

    /// 在从 `y` 起、高 `h` 行的区域正中画横线。
    pub fn line(&mut self, x: i32, y: f64, h: f64, width: f64, color: Color, back: Color) {
        if self.images.available() {
            self.images.line(f64::from(x), y + h / 2.0, width, color);
        } else {
            for column in x..x + round(width) {
                self.put_char(column, y as i32, '─', color, back, 0);
            }
        }
    }

    /// 返回把终端更新为当前帧所需的输出，没有变化时只含光标状态。
    pub fn render(&mut self) -> String {
        let mut out = String::from("\x1b[?2026h\x1b[?25l");
        if self.invalid {
            out.push_str("\x1b[0m\x1b[2J");
            out.push_str(images::CLEAR);
            self.images.reset();
            self.shown.clear();
        }
        self.invalid = false;
        let mut fore = None;
        let mut back = None;
        let mut style = 0;
        let mut at = usize::MAX;
        let width = self.width as usize;
        for (i, cell) in self.next.iter().enumerate() {
            if cell.text == TAIL || self.shown.get(i) == Some(cell) {
                continue;
            }
            if at != i {
                let _ = write!(out, "\x1b[{};{}H", i / width + 1, i % width + 1);
            }
            if style != cell.style {
                style = cell.style;
                out.push_str("\x1b[0");
                if style & BOLD != 0 {
                    out.push_str(";1");
                }
                if style & UNDERLINE != 0 {
                    out.push_str(";4");
                }
                out.push('m');
                fore = None;
                back = None;
            }
            if fore != Some(cell.fore) {
                fore = Some(cell.fore);
                write_color(&mut out, cell.fore, 38, 39);
            }
            if back != Some(cell.back) {
                back = Some(cell.back);
                write_color(&mut out, cell.back, 48, 49);
            }
            out.push(cell.text);
            out.push_str(cell.marks.as_deref().unwrap_or_default());
            // 终端对非 ASCII 字符的宽度判断可能不同，之后重新定位；写满一行后光标位置也不确定。
            let certain = cell.text.is_ascii() && cell.marks.is_none() && !(i + 1).is_multiple_of(width);
            at = if certain { i + 1 } else { usize::MAX };
        }
        out.push_str("\x1b[0m");
        self.images.render(&mut out);
        if let Some((x, y)) = self.cursor {
            let _ = write!(out, "\x1b[{};{}H\x1b[?25h", y + 1, x + 1);
        }
        out.push_str("\x1b[?2026l");
        std::mem::swap(&mut self.next, &mut self.shown);
        out
    }
}

fn write_color(out: &mut String, color: Color, set: u8, reset: u8) {
    let _ = if color == theme::DEFAULT {
        write!(out, "\x1b[{reset}m")
    } else {
        write!(out, "\x1b[{set};2;{};{};{}m", color >> 16 & 255, color >> 8 & 255, color & 255)
    };
}
