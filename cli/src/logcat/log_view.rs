//! 日志区：光标、选区、滚动，以及对链接、折叠与各列的单击。

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::logcat::document::{Document, Para, Pos, Region, Segment};
use crate::logcat::format::{Column, Format};
use crate::logcat::links::{self, Link, Target};
use crate::logcat::log_painter::{LogPainter, Match, Place};
use crate::logcat::message::Message;
use crate::logcat::pattern::Pattern;
use crate::logcat::stack_traces;
use crate::project::Project;
use crate::ui::popup::Area;
use crate::ui::screen::Screen;
use crate::ui::terminal::{ALT, Action, CTRL, Key, KeyName, Mouse, SHIFT};
use crate::ui::theme::{self, Theme};
use crate::util::{is_letter_or_digit, round};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const WHEEL_ROWS: i32 = 3;
const WHEEL_COLUMNS: i32 = 6;
const MAX_MATCHES: usize = 10_000;

/// 日志区要求主界面执行的操作。
pub enum Request {
    Open { link: Link, x: i32, y: i32 },
    ToggleFilter(String),
    ShowMenu { x: i32, y: i32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    Tag,
    App,
    Level,
}

/// 头部中可以加入过滤的部分。
pub struct Hint {
    pub term: String,
    pub name: String,
    pub kind: HintKind,
    /// 在界面上没有显示完整。
    pub cut: bool,
}

struct Hit {
    pos: Pos,
    /// 点在文字上时，所在的一截。
    segment: Option<Segment>,
}

#[derive(Clone, Copy)]
struct Click {
    at: Instant,
    x: i32,
    y: i32,
    count: u32,
}

#[derive(Clone, Copy, PartialEq)]
enum Dragging {
    Bar,
    Selection { moved: bool },
}

/// 重新填充内容前的位置。
pub struct Anchor {
    message: Option<Arc<Message>>,
    index: usize,
    column: usize,
    offset: i32,
}

pub struct LogView {
    pub document: Document,
    pub painter: LogPainter,
    project: Arc<Project>,
    pub area: Area,
    caret: Pos,
    anchor: Pos,
    top: i32,
    scroll_x: i32,
    /// 光标在末尾，但用户已滚动到别处。
    detached: bool,
    /// 用户在末尾输入、尚未换行的文字。
    typed: String,
    dragging: Option<Dragging>,
    last_click: Option<Click>,
}

impl LogView {
    pub fn new(project: Arc<Project>) -> Self {
        Self {
            document: Document::default(),
            painter: LogPainter::default(),
            project,
            area: Area::default(),
            caret: Pos::default(),
            anchor: Pos::default(),
            top: 0,
            scroll_x: 0,
            detached: false,
            typed: String::new(),
            dragging: None,
            last_click: None,
        }
    }

    // ---- 内容 ----

    fn end(&self) -> Pos {
        Pos::new(self.document.end_line(), 0)
    }

    fn is_at_end(&self) -> bool {
        self.caret.line >= self.document.end_line()
    }

    pub fn clear(&mut self) {
        self.document.clear();
        self.typed.clear();
        self.caret = self.end();
        self.anchor = self.caret;
        self.top = 0;
        self.detached = false;
    }

    pub fn is_empty(&self) -> bool {
        self.document.is_empty() && self.typed.is_empty()
    }

    /// 是否自动滚动到最新的内容。
    fn following(&self) -> bool {
        self.is_at_end() && !self.detached
    }

    pub fn append(&mut self, messages: &[Arc<Message>], format: &Format, soft_wrap: bool, limit: usize) {
        if messages.is_empty() {
            return;
        }
        let stick = self.following();
        self.detached = false;
        if !self.typed.is_empty() {
            self.document.append_user_input(std::mem::take(&mut self.typed));
        }
        self.document.append(messages, format, soft_wrap);
        let removed = self.document.trim(limit);
        if stick {
            self.scroll_to_end();
        } else {
            self.top = (self.top - removed).max(0);
            self.caret = self.document.clamp(self.caret);
            self.anchor = self.document.clamp(self.anchor);
        }
    }

    /// 清空内容，返回的位置在重新填充后交给 [`LogView::finish_reload`]。
    pub fn start_reload(&mut self) -> Anchor {
        let message = if self.following() { None } else { self.caret_message() };
        let index = if message.is_some() { self.document.line(self.caret.line).index } else { 0 };
        let anchor = Anchor { message, index, column: self.caret.column, offset: self.document.row_of(self.caret) - self.top };
        self.clear();
        anchor
    }

    /// 让光标与滚动位置留在原来的消息上。
    pub fn finish_reload(&mut self, anchor: &Anchor) {
        let Some(message) = &anchor.message else { return };
        let found = (self.document.first_line()..self.document.end_line()).rev().find(|&id| {
            let line = self.document.line(id);
            line.index == anchor.index && line.message.as_ref().is_some_and(|other| Arc::ptr_eq(other, message))
        });
        if let Some(id) = found {
            let column = self.document.line(id).text.floor_char_boundary(anchor.column);
            self.caret = Pos::new(id, column);
            self.anchor = self.caret;
            self.top = (self.document.row_of(self.caret) - anchor.offset).max(0);
        }
    }

    pub fn set_wrap(&mut self, on: bool) {
        let columns = if on { (self.area.width - 1).max(10) } else { 0 };
        let first = (self.top < self.document.row_count()).then(|| self.document.position(self.top, 0));
        let version = self.document.version();
        self.document.set_wrap(columns);
        if version == self.document.version() {
            return;
        }
        if let Some(first) = first {
            self.top = self.document.row_of(first);
        }
        if on {
            self.scroll_x = 0;
        }
    }

    fn message_at(&self, line: usize) -> Option<&Arc<Message>> {
        let document = &self.document;
        if line >= document.first_line() && line < document.end_line() { document.line(line).message.as_ref() } else { None }
    }

    pub fn caret_message(&self) -> Option<Arc<Message>> {
        self.message_at(self.caret.line).cloned()
    }

    // ---- 选区 ----

    fn selected(&self) -> (Pos, Pos) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selection(&self) -> String {
        let (from, to) = self.selected();
        self.document.text(from, to)
    }

    /// 选区涉及的消息，没有选区时是光标处的消息。
    pub fn selected_messages(&self) -> Vec<Arc<Message>> {
        let (from, to) = self.selected();
        // 选区止于行首时不算选中该行。
        let end = if self.has_selection() && to.column == 0 { to.line } else { to.line + 1 };
        let mut out: Vec<Arc<Message>> = Vec::new();
        for message in (from.line.max(self.document.first_line())..end).filter_map(|id| self.message_at(id)) {
            if !out.last().is_some_and(|last| Arc::ptr_eq(last, message)) {
                out.push(message.clone());
            }
        }
        out
    }

    /// 选区在一行之内时返回选中的文字，没有选区时返回光标所在行，其余返回 `None`。
    pub fn single_line(&self) -> Option<String> {
        if self.caret.line != self.anchor.line || self.is_at_end() {
            return None;
        }
        let text =
            if self.has_selection() { self.selection() } else { stack_traces::without_markers(&self.document.line(self.caret.line).text) };
        Some(text).filter(|text| !text.trim().is_empty())
    }

    pub fn select_all(&mut self) {
        self.anchor = Pos::new(self.document.first_line(), 0);
        self.caret = self.end();
        self.detached = !self.at_bottom();
    }

    // ---- 滚动 ----

    fn max_top(&self) -> i32 {
        (self.document.row_count() + 1 - self.area.height).max(0)
    }

    fn at_bottom(&self) -> bool {
        self.top >= self.max_top()
    }

    pub fn scroll_to_end(&mut self) {
        self.caret = self.end();
        self.anchor = self.caret;
        self.detached = false;
        self.top = self.max_top();
    }

    fn scroll_to(&mut self, row: i32) {
        self.top = row.min(self.max_top()).max(0);
        self.detached = self.is_at_end() && !self.at_bottom();
    }

    fn show_caret(&mut self) {
        let row = self.document.row_of(self.caret);
        self.top = self.top.min(row).max(row - self.area.height + 1);
        let column = self.document.column_of(self.caret, row);
        let visible = self.area.width - 1;
        self.scroll_x = self.scroll_x.min(column).max(column - visible + 1);
    }

    fn move_to(&mut self, pos: Pos, select: bool) {
        self.caret = self.document.clamp(pos);
        if !select {
            self.anchor = self.caret;
        }
        self.detached = false;
        self.show_caret();
    }

    // ---- 绘制 ----

    pub fn draw(&mut self, screen: &mut Screen, theme: &Theme, focused: bool) {
        let Area { x, y, width, height } = self.area;
        if self.following() {
            self.top = self.max_top();
        }
        self.top = self.top.min(self.max_top()).max(0);
        let columns = width - 1;
        self.scroll_x = self.scroll_x.min(self.document.widest() - columns + 1).max(0);
        self.painter.selection = self.selected();
        let count = self.document.row_count();
        for (row, line) in (self.top..=count).zip(y..y + height) {
            if row < count {
                let place = Place { x, y: line, width: columns, scroll: self.scroll_x };
                self.painter.draw(screen, theme, &self.document, row, Some(&self.project), place);
            } else {
                screen.clip(x + columns);
                let end = screen.put(x, line, &self.typed, theme.user_input, theme::DEFAULT);
                screen.clip(screen.width);
                if focused && self.is_at_end() {
                    screen.set_cursor(end.min(x + columns - 1), line);
                }
            }
        }
        let row = self.document.row_of(self.caret);
        if focused && !self.is_at_end() && (self.top..self.top + height).contains(&row) {
            let column = self.document.column_of(self.caret, row) - self.scroll_x;
            if (0..columns).contains(&column) {
                screen.set_cursor(x + column, y + row - self.top);
            }
        }
        self.draw_bar(screen, theme);
    }

    fn bar_size(&self) -> i32 {
        let height = i64::from(self.area.height);
        ((height * height / (i64::from(self.document.row_count()) + 1)) as i32).max(1)
    }

    fn draw_bar(&self, screen: &mut Screen, theme: &Theme) {
        if self.max_top() == 0 {
            return;
        }
        let size = self.bar_size();
        let start = round(f64::from(self.top) * f64::from(self.area.height - size) / f64::from(self.max_top()));
        let color = if self.dragging == Some(Dragging::Bar) { theme.muted } else { theme.border };
        for i in start..start + size {
            screen.put_char(self.area.x + self.area.width - 1, self.area.y + i, '▐', color, theme::DEFAULT, 0);
        }
    }

    // ---- 键盘 ----

    pub fn key(&mut self, key: &Key) {
        if let Some(c) = key.typed() {
            self.type_text(c.encode_utf8(&mut [0; 4]));
            return;
        }
        let row = self.document.row_of(self.caret);
        let column = self.document.column_of(self.caret, row);
        let height = self.area.height;
        let select = key.shift();
        let scrolls = key.ctrl() || key.alt();
        match key.name {
            KeyName::Up if scrolls => self.scroll_to(self.top - 1),
            KeyName::Up if row > 0 => self.move_to(self.document.position(row - 1, column), select),
            KeyName::Down if scrolls => self.scroll_to(self.top + 1),
            KeyName::Down => self.move_to(self.document.position(row + 1, column), select),
            KeyName::PageUp => {
                self.top = (self.top - height + 1).max(0);
                self.move_to(self.document.position((row - height + 1).max(0), column), select);
            }
            KeyName::PageDown => self.move_to(self.document.position(row + height - 1, column), select),
            KeyName::Left => self.move_to(self.before(row), select),
            KeyName::Right => self.move_to(self.after(row), select),
            KeyName::Home if key.ctrl() => self.move_to(Pos::new(self.document.first_line(), 0), select),
            KeyName::Home => self.move_to(self.document.position(row, 0), select),
            KeyName::End if key.ctrl() || self.is_at_end() => {
                if select {
                    self.move_to(self.end(), true);
                } else {
                    self.scroll_to_end();
                }
            }
            KeyName::End => self.move_to(self.document.position(row, i32::MAX), select),
            KeyName::Enter => match self.region_at_caret() {
                Some(region) => self.document.set_expanded(&region, true),
                None => self.type_text("\n"),
            },
            KeyName::Backspace => {
                self.typed.pop();
            }
            _ => {}
        }
    }

    /// 光标停在占位文字上时返回对应的折叠区域。
    fn region_at_caret(&self) -> Option<Region> {
        if self.is_at_end() {
            return None;
        }
        let para = self.document.para(self.document.row(self.document.row_of(self.caret)).line);
        para.segments.iter().find(|segment| segment.line == self.caret.line).and_then(|segment| segment.region)
    }

    /// 光标在段落中的偏移，占位文字视为一个字符。
    fn caret_offset(&self, para: &Para) -> usize {
        para.segments.iter().rev().find(|segment| segment.line == self.caret.line).map_or(0, |segment| {
            segment.start + if segment.region.is_some() { 0 } else { self.caret.column.min(segment.end - segment.start) }
        })
    }

    /// 光标左边一个字符的位置。
    fn before(&self, row: i32) -> Pos {
        if row >= self.document.row_count() {
            return if row > 0 { self.document.position(row - 1, i32::MAX) } else { self.caret };
        }
        let para = self.document.para(self.document.row(row).line);
        let offset = self.caret_offset(&para);
        match para.text[..offset].char_indices().next_back() {
            Some((previous, _)) => para.position(previous),
            None if row == 0 => self.caret,
            None => {
                let first = self.document.row_of(Pos::new(para.line, 0));
                if first > 0 { self.document.position(first - 1, i32::MAX) } else { self.caret }
            }
        }
    }

    /// 光标右边一个字符的位置。
    fn after(&self, row: i32) -> Pos {
        if row >= self.document.row_count() {
            return self.caret;
        }
        let para = self.document.para(self.document.row(row).line);
        let offset = self.caret_offset(&para);
        let segment = para.at(offset);
        match para.text[offset..].chars().next() {
            Some(_) if segment.region.is_some() && segment.end == para.text.len() => Pos::new(para.next, 0),
            Some(_) if segment.region.is_some() => para.position(segment.end),
            Some(c) => para.position(offset + c.len_utf8()),
            None => Pos::new(para.next, 0),
        }
    }

    /// 输入的文字追加在末尾，用来在日志中做标记。
    pub fn type_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for (i, part) in text.split('\n').enumerate() {
            if i > 0 {
                self.document.append_user_input(std::mem::take(&mut self.typed));
            }
            self.typed.push_str(part);
        }
        self.scroll_to_end();
    }

    // ---- 鼠标 ----

    fn hit(&self, x: i32, y: i32) -> Hit {
        let row = self.top + (y - self.area.y).clamp(-1, self.area.height);
        if row < 0 {
            return Hit { pos: self.document.position(0, 0), segment: None };
        }
        if row >= self.document.row_count() {
            return Hit { pos: self.end(), segment: None };
        }
        let row = self.document.row(row);
        let para = self.document.para(row.line);
        let offset = para.offset(&row, (x - self.area.x + self.scroll_x).max(0));
        Hit { pos: para.position(offset), segment: (offset < row.to).then(|| *para.at(offset)) }
    }

    pub fn hint_at_mouse(&self, x: i32, y: i32) -> Option<Hint> {
        if !self.area.contains(x, y) {
            return None;
        }
        let hit = self.hit(x, y);
        if hit.segment?.region.is_none() { self.hint_at(hit.pos) } else { None }
    }

    pub fn hint_at_caret(&self) -> Option<Hint> {
        if self.is_at_end() { None } else { self.hint_at(self.caret) }
    }

    fn hint_at(&self, pos: Pos) -> Option<Hint> {
        let line = self.document.line(pos.line);
        let header = line.header.as_ref()?;
        let message = line.message.as_ref()?;
        let on = |column: Option<Column>| column.filter(|column| (column.start..column.text_end).contains(&pos.column));
        let hint = |key, name: &str, kind, cut| Some(Hint { term: format!("{key}{name}"), name: name.to_owned(), kind, cut });
        if let Some(column) = on(header.tag).filter(|_| !message.tag.is_empty()) {
            return hint("tag:", &message.tag, HintKind::Tag, column.cut);
        }
        if let Some(column) = on(header.app) {
            return hint("package:", message.proc.names().app_name(), HintKind::App, column.cut);
        }
        let level = message.level.filter(|_| header.level.is_some_and(|start| (start..start + 3).contains(&pos.column)))?;
        hint("level:", level.name(), HintKind::Level, false)
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn mouse(&mut self, mouse: &Mouse) -> Option<Request> {
        match mouse.action {
            Action::Wheel if mouse.is_horizontal() => self.scroll_x = (self.scroll_x + mouse.direction() * WHEEL_COLUMNS).max(0),
            Action::Wheel => self.scroll_to(self.top + mouse.direction() * WHEEL_ROWS),
            Action::Press => return self.press(mouse),
            Action::Drag => self.drag(mouse),
            Action::Release => return self.release(mouse),
            Action::Move => {}
        }
        None
    }

    fn press(&mut self, mouse: &Mouse) -> Option<Request> {
        let Mouse { x, y, button, modifiers, .. } = *mouse;
        if button == 0 && x == self.area.x + self.area.width - 1 && self.max_top() > 0 {
            self.dragging = Some(Dragging::Bar);
            self.drag(mouse);
            return None;
        }
        let pos = self.hit(x, y).pos;
        if button == 2 {
            let (from, to) = self.selected();
            if !(from <= pos && pos < to) && pos.line < self.document.end_line() {
                self.caret = pos;
                self.anchor = pos;
                self.detached = false;
            }
            return Some(Request::ShowMenu { x, y });
        }
        if button != 0 {
            return None;
        }
        if modifiers & (CTRL | ALT) != 0 {
            return self.hint_at_mouse(x, y).map(|hint| Request::ToggleFilter(hint.term));
        }
        let at = Instant::now();
        let repeated = self.last_click.filter(|last| at - last.at < DOUBLE_CLICK && (last.x, last.y) == (x, y));
        let count = repeated.map_or(0, |last| last.count) + 1;
        self.last_click = Some(Click { at, x, y, count });
        self.dragging = Some(Dragging::Selection { moved: false });
        let extends = modifiers & SHIFT != 0;
        if pos.line >= self.document.end_line() {
            if extends {
                self.move_to(pos, true);
            } else {
                self.scroll_to_end();
            }
            return None;
        }
        match count {
            1 => {
                self.caret = pos;
                if !extends {
                    self.anchor = pos;
                }
            }
            2 => self.select_word(pos),
            _ => {
                self.anchor = Pos::new(pos.line, 0);
                self.caret = Pos::new(pos.line + 1, 0);
            }
        }
        self.detached = false;
        None
    }

    fn select_word(&mut self, pos: Pos) {
        // 补充平面的字符（如表情）也算作单词的一部分。
        let is_word = |c: char| is_letter_or_digit(c) || c == '_' || c == '$' || c > '\u{FFFF}';
        let text = &self.document.line(pos.line).text;
        let (before, after) = text.split_at(pos.column);
        let from = before.trim_end_matches(is_word).len();
        let mut to = text.len() - after.trim_start_matches(is_word).len();
        if from == to {
            to += after.chars().next().map_or(0, char::len_utf8);
        }
        self.anchor = Pos::new(pos.line, from);
        self.caret = Pos::new(pos.line, to);
    }

    fn drag(&mut self, mouse: &Mouse) {
        let Area { x, y, width, height } = self.area;
        if self.dragging == Some(Dragging::Bar) {
            let size = self.bar_size();
            let start = (mouse.y - y - size / 2).min(height - size).max(0);
            let row = if height == size { 0 } else { round(f64::from(start) * f64::from(self.max_top()) / f64::from(height - size)) };
            self.scroll_to(row);
            return;
        }
        if self.dragging.is_none() || self.last_click.is_some_and(|last| (last.x, last.y) == (mouse.x, mouse.y)) {
            return;
        }
        self.dragging = Some(Dragging::Selection { moved: true });
        if mouse.y < y {
            self.top = (self.top - 1).max(0);
        }
        if mouse.y >= y + height {
            self.top = (self.top + 1).min(self.max_top());
        }
        if mouse.x < x {
            self.scroll_x = (self.scroll_x - 1).max(0);
        }
        if mouse.x >= x + width - 1 {
            self.scroll_x += 1;
        }
        self.caret = self.hit(mouse.x, mouse.y).pos;
        self.detached = self.is_at_end() && !self.at_bottom();
    }

    fn release(&mut self, mouse: &Mouse) -> Option<Request> {
        let single = self.last_click.is_some_and(|last| last.count == 1);
        let click = self.dragging.take() == Some(Dragging::Selection { moved: false }) && single && !self.has_selection();
        if !click {
            return None;
        }
        let hit = self.hit(mouse.x, mouse.y);
        if let Some(region) = hit.segment?.region {
            self.document.set_expanded(&region, true);
            return None;
        }
        let link = links::at(&self.document.line(hit.pos.line).text, &self.project, hit.pos.column)?;
        Some(Request::Open { link, x: mouse.x, y: mouse.y })
    }

    // ---- 折叠 ----

    /// 光标所在的已展开区域。
    pub fn expanded_at_caret(&self) -> Option<Region> {
        self.document.expanded_at(self.caret.line)
    }

    pub fn collapse(&mut self, region: &Region) {
        self.document.set_expanded(region, false);
        self.caret = self.document.clamp(Pos::new(region.start.saturating_sub(1).max(self.document.first_line()), 0));
        self.anchor = self.caret;
        self.show_caret();
    }

    // ---- 查找与堆栈导航 ----

    pub fn search(&mut self, pattern: Option<&Pattern>) {
        self.painter.matches.clear();
        if let Some(pattern) = pattern {
            for id in self.document.first_line()..self.document.end_line() {
                if self.painter.matches.len() >= MAX_MATCHES {
                    break;
                }
                let found = pattern.find_all(&self.document.line(id).text);
                self.painter.matches.extend(found.map(|range| Match { line: id, from: range.start, to: range.end }));
            }
        }
        if self.match_index().is_none() {
            self.painter.current_match = None;
        }
    }

    /// 当前查找结果的序号。
    pub fn match_index(&self) -> Option<usize> {
        let current = self.painter.current_match?;
        self.painter.matches.iter().position(|found| *found == current)
    }

    /// 转到下一个（`forward`）或上一个结果，返回序号。
    pub fn go_to_match(&mut self, forward: bool) -> Option<usize> {
        let matches = &self.painter.matches;
        let last = matches.len().checked_sub(1)?;
        let index = match self.match_index() {
            Some(index) if forward => (index + 1) % matches.len(),
            Some(index) => index.checked_sub(1).unwrap_or(last),
            None => {
                // 从光标处开始，没有更靠后的结果时回到另一端。
                let after = matches.partition_point(|found| Pos::new(found.line, found.from) < self.caret);
                if forward { after % matches.len() } else { after.checked_sub(1).unwrap_or(last) }
            }
        };
        let found = matches[index];
        self.painter.current_match = Some(found);
        self.document.reveal(found.line);
        // 先露出末尾再露出开头，整段都能看到。
        self.move_to(Pos::new(found.line, found.to), false);
        self.move_to(Pos::new(found.line, found.from), false);
        Some(index)
    }

    pub fn has_frames(&self) -> bool {
        (self.document.first_line()..self.document.end_line()).any(|id| self.frame_at(id).is_some())
    }

    /// 该行是堆栈帧且能找到源文件时，返回其链接。
    fn frame_at(&self, id: usize) -> Option<Link> {
        let text = &self.document.line(id).text;
        if !stack_traces::is_frame(text) {
            return None;
        }
        let link = links::find(text, &self.project).into_iter().find(|link| matches!(link.target, Target::Source { .. }))?;
        (!self.document.is_hidden(id)).then_some(link)
    }

    /// 转到下一个或上一个堆栈帧并打开源文件，到头后从另一端继续。
    pub fn go_to_frame(&mut self, forward: bool) -> Option<Request> {
        let first = self.document.first_line();
        let count = self.document.end_line() - first;
        let last = count.checked_sub(1)?;
        let start = (self.caret.line - first).min(if forward { last } else { count });
        let order = (1..=count).map(|i| first + (if forward { start + i } else { start + count - i }) % count);
        let (id, link) = order.into_iter().find_map(|id| Some((id, self.frame_at(id)?)))?;
        self.move_to(Pos::new(id, link.from), false);
        let row = self.document.row_of(self.caret);
        let column = (self.document.column_of(self.caret, row) - self.scroll_x).max(0);
        Some(Request::Open { link, x: self.area.x + column, y: self.area.y + row - self.top })
    }
}
