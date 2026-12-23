//! 列表弹窗：右键菜单、下拉框、过滤历史与补全。

use std::rc::Rc;

use crate::ui::icon::Icon;
use crate::ui::popup::{Area, Popup, Response, Task, draw_frame, side_back};
use crate::ui::screen::{self, Screen};
use crate::ui::terminal::{Action, Key, KeyName, Mouse};
use crate::ui::theme::{self, Theme};
use crate::ui::width;

const MAX_ROWS: usize = 20;

/// 切换收藏，参数为新的状态。
type OnStar<A> = Rc<dyn Fn(&mut A, bool)>;

pub struct Item<A> {
    /// 供后台任务完成后找到这一项，0 表示不需要。
    pub id: u64,
    pub text: String,
    /// 右侧的灰色文字。
    pub detail: String,
    /// 紧跟在文字后的灰色文字。
    pub suffix: String,
    pub tooltip: Option<String>,
    separator: bool,
    pub disabled: bool,
    pub bold: bool,
    /// 单选标记，`None` 时不显示。
    pub checked: Option<bool>,
    /// 收藏标记，`None` 时不显示。
    pub starred: Option<bool>,
    action: Option<Task<A>>,
    pub on_star: Option<OnStar<A>>,
    pub on_delete: Option<Task<A>>,
}

// 派生的实现会要求 `A` 也有默认值，[`Menu`] 同理。
impl<A> Default for Item<A> {
    fn default() -> Self {
        Self {
            id: 0,
            text: String::new(),
            detail: String::new(),
            suffix: String::new(),
            tooltip: None,
            separator: false,
            disabled: false,
            bold: false,
            checked: None,
            starred: None,
            action: None,
            on_star: None,
            on_delete: None,
        }
    }
}

impl<A> Item<A> {
    pub fn new(text: impl Into<String>, action: impl FnOnce(&mut A) + 'static) -> Self {
        Self { text: text.into(), action: Some(Box::new(action)), ..Self::default() }
    }

    /// 只用来说明，不能选择。
    pub fn note(text: impl Into<String>) -> Self {
        Self { text: text.into(), disabled: true, ..Self::default() }
    }

    pub fn separator() -> Self {
        Self { separator: true, ..Self::default() }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.disabled = !enabled;
        self
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    fn selectable(&self) -> bool {
        !self.separator && !self.disabled
    }

    /// 单选与收藏标记占的列数。
    fn marks(&self) -> i32 {
        2 * (i32::from(self.checked.is_some()) + i32::from(self.starred.is_some()))
    }
}

pub struct Menu<A> {
    pub items: Vec<Item<A>>,
    /// 期望的左上角；放不下时向上或向左移。
    anchor_x: i32,
    anchor_y: i32,
    /// 在按钮的侧面，放不下时只上移到刚好放得下，仍紧挨着按钮。
    beside: bool,
    pub min_width: i32,
    /// 列表下方的提示。
    pub footer: Option<&'static str>,
    /// 补全列表出现时不抢占文本框的左右键等按键。
    pub completion: bool,
    pub selected: Option<usize>,
    scroll: usize,
    area: Area,
}

impl<A> Default for Menu<A> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            anchor_x: 0,
            anchor_y: 0,
            beside: false,
            min_width: 0,
            footer: None,
            completion: false,
            selected: None,
            scroll: 0,
            area: Area::default(),
        }
    }
}

impl<A> Menu<A> {
    pub fn new(x: i32, y: i32, items: Vec<Item<A>>) -> Self {
        Self { items, anchor_x: x, anchor_y: y, ..Self::default() }
    }

    /// 在工具栏按钮的右侧弹出，`(x, y)` 为按钮的右上角。
    pub fn beside(x: i32, y: i32, items: Vec<Item<A>>) -> Self {
        Self { beside: true, ..Self::new(x, y, items) }
    }

    /// 高为 `wanted` 的菜单在屏幕上的首行与高度，高度不小于 `least`。
    fn rows(&self, wanted: i32, least: i32, screen: i32) -> (i32, i32) {
        let below = screen - self.anchor_y;
        let above = self.anchor_y - 1;
        let up = !self.beside && wanted > below && above > below;
        let room = if self.beside {
            screen
        } else if up {
            above
        } else {
            below
        };
        let height = wanted.min(room).max(least);
        let y = if up { above - height } else { self.anchor_y.min(screen - height) };
        (y.max(0), height)
    }

    fn visible(&self) -> usize {
        (self.area.height - 2 - i32::from(self.footer.is_some())).max(0) as usize
    }

    /// 转到下一个（`by` 为 1）或上一个（-1）可以选择的项，到头后从另一端继续。
    fn step(&mut self, by: i32) {
        let size = self.items.len() as i32;
        let mut next = match self.selected {
            Some(index) => index as i32,
            None if by < 0 => size,
            None => -1,
        };
        for _ in 0..size {
            next = (next + by).rem_euclid(size);
            if self.items[next as usize].selectable() {
                self.selected = Some(next as usize);
                return;
            }
        }
    }

    fn choose(&mut self) -> Response<A> {
        match self.selected.and_then(|index| self.items.get_mut(index)) {
            Some(item) if item.selectable() => Response { close: true, task: item.action.take(), ..Response::default() },
            _ => Response::default(),
        }
    }

    fn delete(&mut self, index: usize) -> Response<A> {
        let item = self.items.remove(index);
        self.selected = self.items.len().checked_sub(1).map(|last| index.min(last));
        Response { close: self.items.is_empty(), task: item.on_delete, ..Response::default() }
    }

    fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        let row = y - self.area.y - 1;
        let inside = x > self.area.x && x < self.area.x + self.area.width - 1 && (0..self.visible() as i32).contains(&row);
        Some(self.scroll + row.max(0) as usize).filter(|index| inside && *index < self.items.len())
    }

    fn select_at(&mut self, mouse: &Mouse) {
        if let Some(index) = self.item_at(mouse.x, mouse.y).filter(|index| self.items[*index].selectable()) {
            self.selected = Some(index);
        }
    }

    fn is_on_star(&self, item: &Item<A>, x: i32) -> bool {
        let column = self.area.x + 2 + if item.checked.is_some() { 2 } else { 0 };
        item.starred.is_some() && (column - 1..=column).contains(&x)
    }

    fn is_on_delete(&self, item: &Item<A>, x: i32) -> bool {
        item.on_delete.is_some() && x >= self.area.x + self.area.width - 4
    }

    fn draw_item(&self, screen: &mut Screen, theme: &Theme, item: &Item<A>, line: i32, current: bool) {
        let Area { x, width, .. } = self.area;
        if item.separator {
            for column in x + 1..x + width - 1 {
                screen.put_char(column, line, '─', theme.border, theme.popup, 0);
            }
            return;
        }
        let back = if current { screen.row_panel(x + 1, line, width - 2, theme.selected_row) } else { theme.popup };
        let fore = if item.disabled { theme.muted } else { theme::DEFAULT };
        let mut right = x + width - 2;
        if item.on_delete.is_some() {
            if current {
                screen.small_icon(right - 2, line, Icon::Close, theme.icon, back);
            }
            right -= 2;
        }
        if !item.detail.is_empty() {
            right -= width::of(&item.detail);
            screen.put(right, line, &item.detail, theme.muted, back);
            right -= 2;
        }
        let mut column = x + 2;
        if let Some(checked) = item.checked {
            screen.put(column, line, if checked { "✓" } else { " " }, fore, back);
            column += 2;
        }
        if let Some(starred) = item.starred {
            let (icon, color) = if starred { (Icon::Favorite, theme.accent) } else { (Icon::NotFavorite, theme.icon) };
            screen.small_icon(column - 1, line, icon, color, back);
            column += 2;
        }
        screen.clip(right);
        let style = if item.bold { screen::BOLD } else { 0 };
        column = screen.put_styled(column, line, &width::fit(&item.text, right - column), fore, back, style);
        if column < right {
            screen.put(column, line, &width::fit(&item.suffix, right - column), theme.muted, back);
        }
        screen.clip(screen.width);
    }
}

impl<A: 'static> Popup<A> for Menu<A> {
    fn layout(&mut self, screen: &Screen) {
        let text = self.items.iter().map(|item| width::of(&item.text) + width::of(&item.suffix) + item.marks()).max().unwrap_or(0);
        let detail = self.items.iter().map(|item| width::of(&item.detail) + if item.on_delete.is_some() { 2 } else { 0 });
        let detail = detail.max().unwrap_or(0);
        let content = (text + if detail > 0 { detail + 3 } else { 0 }).max(self.footer.map_or(0, width::of));
        let width = screen.width.min(self.min_width.max(content + 4));
        let extra = 2 + i32::from(self.footer.is_some());
        let wanted = MAX_ROWS.min(self.items.len()) as i32 + extra;
        let (y, height) = self.rows(wanted, extra + 1, screen.height);
        self.area = Area { x: self.anchor_x.min(screen.width - width).max(0), y, width, height };
        let visible = self.visible();
        if let Some(selected) = self.selected {
            self.scroll = self.scroll.min(selected).max((selected + 1).saturating_sub(visible));
        }
        self.scroll = self.scroll.min(self.items.len().saturating_sub(visible));
    }

    fn area(&self) -> Area {
        self.area
    }

    fn draw(&mut self, screen: &mut Screen, theme: &Theme) {
        let Area { x, y, width, height } = self.area;
        draw_frame(screen, theme, self.area, None);
        let visible = self.visible();
        for (row, (index, item)) in self.items.iter().enumerate().skip(self.scroll).take(visible).enumerate() {
            self.draw_item(screen, theme, item, y + 1 + row as i32, self.selected == Some(index));
        }
        if self.items.len() > visible {
            let thumb = 1 + self.scroll * visible.saturating_sub(1) / (self.items.len() - visible);
            let back = side_back(screen, theme, self.area);
            screen.put_char(x + width - 1, y + thumb as i32, '┃', theme.muted, back, 0);
        }
        if let Some(footer) = self.footer {
            screen.put(x + 2, y + height - 2, &width::fit(footer, width - 4), theme.muted, theme.popup);
        }
    }

    fn key(&mut self, key: &Key) -> Response<A> {
        match key.name {
            KeyName::Up => self.step(-1),
            KeyName::Down => self.step(1),
            KeyName::PageUp => {
                for _ in 0..self.visible() {
                    if self.selected.is_some_and(|index| index > 0) {
                        self.step(-1);
                    }
                }
            }
            KeyName::PageDown => {
                for _ in 0..self.visible() {
                    if self.selected.is_none_or(|index| index + 1 < self.items.len()) {
                        self.step(1);
                    }
                }
            }
            KeyName::Esc => return Response::close(),
            KeyName::Enter if !self.completion || self.selected.is_some() => return self.choose(),
            KeyName::Tab if self.completion => {
                if self.selected.is_none() {
                    self.step(1);
                }
                return self.choose();
            }
            KeyName::Delete | KeyName::Backspace if !self.completion => {
                if let Some(index) = self.selected.filter(|index| self.items[*index].on_delete.is_some()) {
                    return self.delete(index);
                }
            }
            KeyName::Enter | KeyName::Tab => return Response::unused(),
            _ if self.completion => return Response::unused(),
            _ => {}
        }
        Response::default()
    }

    fn mouse(&mut self, mouse: &Mouse) -> Response<A> {
        match mouse.action {
            Action::Move | Action::Drag => self.select_at(mouse),
            Action::Wheel if mouse.button <= 1 => {
                let max = self.items.len().saturating_sub(self.visible());
                self.scroll = self.scroll.saturating_add_signed(mouse.direction() as isize).min(max);
                self.select_at(mouse);
            }
            Action::Release if mouse.button == 0 => {
                let Some(index) = self.item_at(mouse.x, mouse.y).filter(|index| self.items[*index].selectable()) else {
                    return Response::default();
                };
                self.selected = Some(index);
                let item = &self.items[index];
                if self.is_on_star(item, mouse.x) {
                    let item = &mut self.items[index];
                    let starred = !item.starred.unwrap_or(false);
                    item.starred = Some(starred);
                    if let Some(on_star) = item.on_star.clone() {
                        return Response::run(move |app| on_star(app, starred));
                    }
                } else if self.is_on_delete(item, mouse.x) {
                    return self.delete(index);
                } else {
                    return self.choose();
                }
            }
            _ => {}
        }
        Response::default()
    }

    fn tooltip(&self, x: i32, y: i32) -> Option<String> {
        let item = &self.items[self.item_at(x, y)?];
        if self.is_on_star(item, x) {
            Some(String::from(if item.starred == Some(true) { "Remove from favorites" } else { "Add to Favorites" }))
        } else if self.is_on_delete(item, x) {
            Some(String::from("Delete item   Delete"))
        } else {
            item.tooltip.clone()
        }
    }

    fn as_menu(&mut self) -> Option<&mut Self> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    type Menu = super::Menu<()>;

    #[test]
    fn stays_next_to_button() {
        // 放得下时与按钮顶端对齐，否则底端与屏幕对齐。
        assert_eq!(Menu::beside(5, 4, Vec::new()).rows(5, 3, 16), (4, 5));
        assert_eq!(Menu::beside(5, 14, Vec::new()).rows(5, 3, 16), (11, 5));
        assert_eq!(Menu::beside(5, 14, Vec::new()).rows(20, 3, 16), (0, 16));
        // 下拉框翻到上方，不盖住所属的一行。
        assert_eq!(Menu::new(5, 14, Vec::new()).rows(5, 3, 16), (8, 5));
    }
}
