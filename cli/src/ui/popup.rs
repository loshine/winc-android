//! 浮在主界面上的一层：菜单、补全列表或对话框。`A` 是主界面，弹窗通过 [`Task`] 操作它。

use crate::ui::images::Style;
use crate::ui::menu::Menu;
use crate::ui::screen::{self, Screen};
use crate::ui::terminal::{Key, Mouse};
use crate::ui::theme::{self, Color, Theme};
use crate::ui::width;

/// 从边框到标题下内容的行列数：左右各 [`SIDE`]，上方含标题，下方含空行。
pub const SIDE: i32 = 3;
pub const TOP: i32 = 3;
pub const BOTTOM: i32 = 2;

/// 弹窗要求主界面执行的操作。
pub type Task<A> = Box<dyn FnOnce(&mut A)>;

/// 弹窗处理按键或鼠标的结果。
pub struct Response<A> {
    /// 按键未被使用时可以交给下层处理。
    pub unused: bool,
    /// 关闭弹窗，在执行 `task` 之前。
    pub close: bool,
    pub task: Option<Task<A>>,
}

// 派生的实现会要求 `A` 也有默认值。
impl<A> Default for Response<A> {
    fn default() -> Self {
        Self { unused: false, close: false, task: None }
    }
}

impl<A> Response<A> {
    pub fn unused() -> Self {
        Self { unused: true, ..Self::default() }
    }

    pub fn close() -> Self {
        Self { close: true, ..Self::default() }
    }

    pub fn run(task: impl FnOnce(&mut A) + 'static) -> Self {
        Self { task: Some(Box::new(task)), ..Self::default() }
    }

    pub fn close_and_run(task: impl FnOnce(&mut A) + 'static) -> Self {
        Self { close: true, ..Self::run(task) }
    }
}

/// 占用的单元格。
#[derive(Clone, Copy, Default, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

pub trait Popup<A> {
    /// 决定大小与位置，每次绘制前调用。
    fn layout(&mut self, screen: &Screen);

    fn area(&self) -> Area;

    fn draw(&mut self, screen: &mut Screen, theme: &Theme);

    fn key(&mut self, key: &Key) -> Response<A>;

    fn mouse(&mut self, mouse: &Mouse) -> Response<A>;

    fn paste(&mut self, _text: &str) {}

    /// 鼠标处的提示文字。
    fn tooltip(&self, _x: i32, _y: i32) -> Option<String> {
        None
    }

    /// 菜单在点击外部时关闭，对话框不会。
    fn as_menu(&mut self) -> Option<&mut Menu<A>> {
        None
    }
}

/// 画边框与背景，盖住此前画的底板。占用区域最外一圈单元格，标题在其内的第一行。
///
/// 能显示图片时，上下边框位于首行与末行的中间，使上下内边距与左右的一列相当。
pub fn draw_frame(screen: &mut Screen, theme: &Theme, area: Area, title: Option<&str>) {
    let Area { x, y, width, height } = area;
    let right = x + width - 1;
    let bottom = y + height - 1;
    screen.images.next_layer();
    if is_image(screen, area) {
        screen.images.frame(x, y, width, height, theme.frame);
    } else {
        for column in x + 1..right {
            screen.put_char(column, y, '─', theme.border, theme.popup, 0);
            screen.put_char(column, bottom, '─', theme.border, theme.popup, 0);
        }
        for (column, row, corner) in [(x, y, '╭'), (right, y, '╮'), (x, bottom, '╰'), (right, bottom, '╯')] {
            screen.put_char(column, row, corner, theme.border, theme.popup, 0);
        }
    }
    screen.fill(x + 1, y + 1, width - 2, height - 2, theme.popup);
    draw_sides(screen, theme, area);
    if let Some(title) = title {
        let text = width::fit(title, width - 4);
        screen.put_styled(x + (width - width::of(&text)) / 2, y + 1, &text, theme::DEFAULT, theme.popup, screen::BOLD);
    }
}

/// 画左右边框，用来盖掉内容越界的部分。
pub fn draw_sides(screen: &mut Screen, theme: &Theme, area: Area) {
    let side = if is_image(screen, area) { ' ' } else { '│' };
    let back = side_back(screen, theme, area);
    for row in area.y + 1..area.y + area.height - 1 {
        screen.put_char(area.x, row, side, theme.border, back, 0);
        screen.put_char(area.x + area.width - 1, row, side, theme.border, back, 0);
    }
}

/// 左右边框所在单元格的背景色，边框是图片时不能挡住它。
pub fn side_back(screen: &Screen, theme: &Theme, area: Area) -> Color {
    if is_image(screen, area) { theme::DEFAULT } else { theme.popup }
}

/// 边框是否画成图片。窗口极小时弹窗可能超出屏幕，此时只能用文字。
fn is_image(screen: &Screen, area: Area) -> bool {
    screen.images.available() && area.height > 2 && area.y + area.height <= screen.height
}

/// 按钮的外观。
#[derive(Clone, Copy, Default)]
pub struct ButtonLook {
    pub disabled: bool,
    pub primary: bool,
    pub focused: bool,
}

/// 画按钮，文字左右各留两列。
pub fn draw_button(screen: &mut Screen, theme: &Theme, x: i32, y: i32, label: &str, look: ButtonLook) {
    let style = if look.primary {
        theme::solid(theme.primary)
    } else {
        Style { fallback: theme.hover, ..theme::outlined(theme.popup, theme.border) }
    };
    let fore = if look.disabled {
        theme.muted
    } else if look.primary {
        theme.primary_text
    } else {
        theme::DEFAULT
    };
    let back = screen.row_panel(x, y, width::of(label) + 4, style);
    let text_style = if look.focused { screen::BOLD | screen::UNDERLINE } else { 0 };
    screen.put_styled(x, y, &format!("  {label}  "), fore, back, text_style);
}
