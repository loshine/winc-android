//! 单行文本框。文字中的位置以字节为单位。

use std::ops::Range;

use crate::ui::screen::Screen;
use crate::ui::terminal::{Key, KeyName};
use crate::ui::theme::{self, Color, Theme};
use crate::ui::width;
use crate::util::{is_letter_or_digit, regex};

const MAX_UNDO: usize = 200;
/// 底板左右超出文字的列数。小于半列，使相隔一个空格的两块不相连。
const CHIP_PADDING: f64 = 0.4;

/// 突出显示的一段文字。
#[derive(Clone, Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub fore: Color,
    pub back: Color,
}

#[derive(Default)]
pub struct TextField {
    text: String,
    undo: Vec<String>,
    redo: Vec<String>,
    cursor: usize,
    anchor: usize,
    scroll: usize,
    changed: bool,
    pub placeholder: &'static str,
}

impl TextField {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { cursor: text.len(), anchor: text.len(), text, ..Self::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// 上次调用之后文字是否变过。
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn set(&mut self, value: &str) {
        if value != self.text {
            self.replace(0..self.text.len(), value);
        }
    }

    pub fn replace(&mut self, range: Range<usize>, value: &str) {
        self.undo.push(self.text.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.cursor = range.start + value.len();
        self.anchor = self.cursor;
        self.text.replace_range(range, value);
        self.after_change();
    }

    fn after_change(&mut self) {
        self.scroll = self.text.floor_char_boundary(self.scroll);
        self.changed = true;
    }

    fn selected(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn insert(&mut self, value: &str) {
        // 单行文本框，粘贴的换行换成空格。
        let line = regex!(r"[\r\n]+").replace_all(value, " ");
        let line = regex!(r"[\x00-\x1F\x7F]").replace_all(&line, "");
        if !line.is_empty() || self.cursor != self.anchor {
            self.replace(self.selected(), &line);
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    pub fn selection(&self) -> &str {
        &self.text[self.selected()]
    }

    fn restore(&mut self, from: fn(&mut Self) -> &mut Vec<String>, to: fn(&mut Self) -> &mut Vec<String>) {
        let Some(value) = from(self).pop() else { return };
        let current = std::mem::replace(&mut self.text, value);
        to(self).push(current);
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.after_change();
    }

    /// 处理按键，返回是否已使用。
    pub fn key(&mut self, key: &Key) -> bool {
        if let Some(c) = key.typed() {
            self.insert(c.encode_utf8(&mut [0; 4]));
            return true;
        }
        let by_word = key.ctrl() || key.alt();
        let collapse = !key.shift() && self.cursor != self.anchor;
        match key.name {
            KeyName::Left => {
                let to = if collapse { self.selected().start } else { self.step_back(by_word) };
                self.go(to, key.shift());
            }
            KeyName::Right => {
                let to = if collapse { self.selected().end } else { self.step_forward(by_word) };
                self.go(to, key.shift());
            }
            KeyName::Home => self.go(0, key.shift()),
            KeyName::End => self.go(self.text.len(), key.shift()),
            KeyName::Backspace => self.delete(self.step_back(by_word)),
            KeyName::Delete => self.delete(self.step_forward(by_word)),
            _ if key.is_ctrl('a') => self.select_all(),
            _ if key.is_ctrl('e') => self.go(self.text.len(), false),
            _ if key.is_ctrl('u') => self.delete(0),
            _ if key.is_ctrl('k') => self.delete(self.text.len()),
            _ if key.is_ctrl('w') => self.delete(self.step_back(true)),
            _ if key.is_ctrl('z') => self.restore(|field| &mut field.undo, |field| &mut field.redo),
            // macOS 终端把 Option + 方向键发送为 Alt + b / f。
            _ if key.is_alt('b') => self.go(self.step_back(true), false),
            _ if key.is_alt('f') => self.go(self.step_forward(true), false),
            _ => return false,
        }
        true
    }

    fn go(&mut self, to: usize, select: bool) {
        self.cursor = to;
        if !select {
            self.anchor = to;
        }
    }

    /// 删除选中的文字，没有选中时删除光标与 `to` 之间的文字。
    fn delete(&mut self, to: usize) {
        let other = if self.cursor != self.anchor { self.anchor } else { to };
        if other != self.cursor {
            self.replace(self.cursor.min(other)..self.cursor.max(other), "");
        }
    }

    fn step_back(&self, by_word: bool) -> usize {
        self.cursor - step(self.text[..self.cursor].chars().rev(), by_word)
    }

    fn step_forward(&self, by_word: bool) -> usize {
        self.cursor + step(self.text[self.cursor..].chars(), by_word)
    }

    /// 列对应的位置。
    pub fn offset_at(&self, column: i32) -> usize {
        let mut x = 0;
        for (i, c) in self.text[self.scroll..].char_indices() {
            x += width::of_char(c);
            if x > column {
                return self.scroll + i;
            }
        }
        self.text.len()
    }

    pub fn click(&mut self, column: i32, select: bool) {
        self.go(self.offset_at(column.max(0)), select);
    }

    /// 位置在文本框中的列。
    pub fn column_of(&self, offset: usize) -> i32 {
        width::of(&self.text[self.scroll..offset.max(self.scroll)])
    }

    /// 画在 `(x, y)` 起的 `width` 列中。
    pub fn draw(&mut self, screen: &mut Screen, theme: &Theme, (x, y, width): (i32, i32, i32), focused: bool, back: Color) {
        self.draw_with(screen, theme, (x, y, width), focused, back, &[], 1.0);
    }

    /// `spans` 的底色画成高 `chip_height` 行的圆角底板。
    #[expect(clippy::too_many_arguments, reason = "后两个只有过滤框用到")]
    pub fn draw_with(
        &mut self,
        screen: &mut Screen,
        theme: &Theme,
        (x, y, width): (i32, i32, i32),
        focused: bool,
        back: Color,
        spans: &[Span],
        chip_height: f64,
    ) {
        self.scroll = self.scroll.min(self.cursor);
        while self.scroll < self.cursor && self.column_of(self.cursor) >= width {
            self.scroll = self.text.ceil_char_boundary(self.scroll + 1);
        }
        screen.fill(x, y, width, 1, back);
        if self.text.is_empty() {
            screen.put(x, y, &width::fit(self.placeholder, width), theme.muted, back);
        }
        let mut backs = vec![back; self.text.len()];
        let mut fore = vec![theme::DEFAULT; self.text.len()];
        for span in spans {
            fore[span.range.clone()].fill(span.fore);
            backs[span.range.clone()].fill(span.back);
        }
        if back == theme::DEFAULT {
            self.draw_chips(screen, (x, y, width), &mut backs, chip_height);
        }
        let selected = if focused { self.selected() } else { 0..0 };
        let mut column = 0;
        screen.clip(x + width);
        for (i, c) in self.text[self.scroll..].char_indices() {
            if column >= width {
                break;
            }
            let i = self.scroll + i;
            let back = if selected.contains(&i) { theme.text_selection } else { backs[i] };
            column += screen.put_char(x + column, y, c, fore[i], back, 0);
        }
        screen.clip(screen.width);
        if focused {
            screen.set_cursor(x + self.column_of(self.cursor).min(width - 1), y);
        }
    }

    /// 把连续的底色画成左右略宽于文字的圆角底板，并从 `backs` 中去掉。
    fn draw_chips(&self, screen: &mut Screen, (x, y, width): (i32, i32, i32), backs: &mut [Color], height: f64) {
        let mut start = self.scroll;
        while start < backs.len() {
            let color = backs[start];
            let end = backs[start..].iter().position(|other| *other != color).map_or(backs.len(), |count| start + count);
            let left = self.column_of(start);
            let right = self.column_of(end).min(width);
            if color != theme::DEFAULT && left < right {
                let from = f64::from(x + left) - CHIP_PADDING;
                let top = f64::from(y) + (1.0 - height) / 2.0;
                if screen.plate(from, top, f64::from(right - left) + 2.0 * CHIP_PADDING, height, theme::solid(color)) {
                    backs[start..end].fill(theme::DEFAULT);
                }
            }
            start = end;
        }
    }
}

/// 移动一个字符，或移过空白与一个单词，返回经过的字节数。
fn step(chars: impl Iterator<Item = char>, by_word: bool) -> usize {
    let mut size = 0;
    let mut seen_word = false;
    for c in chars {
        if by_word {
            let word = is_letter_or_digit(c) || c == '_';
            if seen_word && !word {
                break;
            }
            seen_word |= word;
        }
        size += c.len_utf8();
        if !by_word {
            break;
        }
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::terminal::CTRL;

    #[test]
    fn edits_by_character_and_word() {
        let press = |field: &mut TextField, name, modifiers| field.key(&Key { name, modifiers });
        let mut field = TextField::new("标签 tag:foo");
        press(&mut field, KeyName::Backspace, CTRL);
        assert_eq!(field.text(), "标签 tag:");
        press(&mut field, KeyName::Home, 0);
        press(&mut field, KeyName::Delete, 0);
        assert_eq!((field.text(), field.cursor()), ("签 tag:", 0));
        field.insert("a\r\nb\u{1b}");
        assert_eq!(field.text(), "a b签 tag:");
        press(&mut field, KeyName::Char('z'), CTRL);
        assert_eq!(field.text(), "签 tag:");
        assert!(field.take_changed() && !field.take_changed());
        assert_eq!((field.offset_at(1), field.offset_at(2)), (0, 3));
    }
}
