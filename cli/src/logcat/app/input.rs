//! 键盘、鼠标与查找。

use std::time::{Duration, Instant};

use super::{App, Focus};
use crate::logcat::log_view::Request;
use crate::logcat::pattern::Pattern;
use crate::logcat::popups::{Item, Menu};
use crate::logcat::{completion, links::Target};
use crate::ui::terminal::{Action, Event, Key, KeyName, Mouse};
use crate::util::is_letter_or_digit;

const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
const INTERRUPT: Duration = Duration::from_secs(2);

impl App {
    pub(super) fn handle(&mut self, event: Event) {
        match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(&mouse),
            Event::Paste(text) => self.paste(&text),
            Event::Size { columns, rows } => {
                if (columns, rows) != (self.screen.width, self.screen.height) {
                    self.screen.resize(columns, rows);
                }
            }
            Event::Color { index, color } => {
                if self.colors[index] != color {
                    self.colors[index] = color;
                    self.theme = None;
                }
            }
            Event::ColorsChanged | Event::FocusGained => self.terminal.query_colors(),
            Event::Cell { width, height } => self.screen.images.set_cell(width, height),
            Event::ImagesSupported => self.screen.images.set_supported(),
            Event::Closed => self.running = false,
        }
    }

    pub(super) fn set_focus(&mut self, focus: Focus) {
        if self.focus == focus {
            return;
        }
        if self.focus == Focus::Filter {
            self.add_to_history();
            self.close_completion();
        }
        self.focus = focus;
    }

    fn paste(&mut self, text: &str) {
        if self.completion().is_none()
            && let Some(top) = self.popups.last_mut()
        {
            top.popup.paste(text);
            return;
        }
        match self.focus {
            Focus::Filter => self.filter_field.insert(text),
            Focus::Find => self.find.field.insert(text),
            Focus::Log => self.view.type_text(text),
        }
    }

    fn key(&mut self, key: &Key) {
        self.tooltip = None;
        if key.is_ctrl('c') {
            self.interrupt();
            return;
        }
        if let Some(top) = self.popups.last_mut() {
            let response = top.popup.key(key);
            let goes_on = response.unused && top.popup.as_menu().is_some_and(|menu| menu.completion);
            self.respond(response);
            if !goes_on {
                return;
            }
        }
        if self.shortcut(key) {
            return;
        }
        match self.focus {
            Focus::Filter => self.filter_key(key),
            Focus::Find => self.find_key(key),
            Focus::Log => match key.name {
                KeyName::Tab => self.set_focus(Focus::Filter),
                KeyName::Esc if self.find.open => self.close_find(),
                _ if key.is_ctrl('a') => self.view.select_all(),
                _ => self.view.key(key),
            },
        }
    }

    /// Ctrl+C 有选中的文字时复制，否则连按两次退出。
    fn interrupt(&mut self) {
        let text = match self.focus {
            Focus::Filter => self.filter_field.selection().to_owned(),
            Focus::Find => self.find.field.selection().to_owned(),
            Focus::Log => self.view.selection(),
        };
        if !text.is_empty() && self.popups.is_empty() {
            self.terminal.copy(&text);
        } else if self.last_interrupt.is_some_and(|last| last.elapsed() < INTERRUPT) {
            self.running = false;
        } else {
            self.last_interrupt = Some(Instant::now());
            self.notify("Press Ctrl+C again to exit", false, Vec::new());
        }
    }

    fn shortcut(&mut self, key: &Key) -> bool {
        match key.name {
            KeyName::F3 => {
                if self.find.open {
                    self.go_to_match(!key.shift());
                }
            }
            _ if key.is_ctrl(' ') => {
                self.set_focus(Focus::Filter);
                self.complete();
            }
            _ if key.is_ctrl('l') => {
                if self.can_clear() {
                    self.clear_logcat();
                }
            }
            _ if key.is_ctrl('p') => {
                if self.connected.is_some() {
                    self.toggle_pause();
                }
            }
            _ if key.is_ctrl('r') => self.restart(),
            _ if key.is_ctrl('g') => self.view.scroll_to_end(),
            _ if key.is_ctrl('t') => self.toggle_soft_wrap(),
            _ if key.is_ctrl('o') => self.show_formats(),
            _ if key.is_ctrl('y') => self.use_view(!self.state.compact_view),
            _ if key.is_ctrl('f') => self.open_find(),
            _ if key.is_ctrl('s') => {
                if self.can_export() {
                    self.export_file();
                }
            }
            _ => return false,
        }
        true
    }

    fn filter_key(&mut self, key: &Key) {
        match key.name {
            KeyName::Tab | KeyName::Esc => self.set_focus(Focus::Log),
            KeyName::Enter => self.add_to_history(),
            KeyName::Down => {
                if self.completion().is_none() {
                    self.show_history();
                }
            }
            _ => {
                let before = self.filter_field.text().to_owned();
                self.filter_field.key(key);
                let typed_word = key.typed().is_some_and(|c| is_letter_or_digit(c) || c == '-');
                let changed = before != self.filter_field.text();
                if typed_word || (changed && self.completion().is_some()) {
                    self.complete();
                } else {
                    self.close_completion();
                }
            }
        }
    }

    /// 显示光标处的补全。
    fn complete(&mut self) {
        self.close_completion();
        let values = completion::Values {
            tags: &self.tags,
            packages: &self.packages,
            processes: &self.processes,
            history: if self.state.history_in_completion { self.state.saved_filters() } else { Vec::new() },
            android_project: self.project.is_android(),
        };
        let result = completion::complete(self.filter_field.text(), self.filter_field.cursor(), &values);
        if result.candidates.is_empty() {
            return;
        }
        let from = result.from;
        let items = result.candidates.into_iter().map(|candidate| {
            let text = candidate.text.clone();
            Item::new(candidate.text, move |app| {
                let cursor = app.filter_field.cursor();
                app.filter_field.replace(from..cursor, &text);
            })
            .detail(candidate.hint)
        });
        let mut menu = Menu::new(self.filter_x + self.filter_field.column_of(from) - 2, self.filter_y + 1, items.collect());
        menu.completion = true;
        menu.footer = Some(completion::HINTS[self.hint_index % completion::HINTS.len()]);
        menu.selected = Some(0);
        self.hint_index += 1;
        self.open(Box::new(menu));
    }

    fn mouse(&mut self, mouse: &Mouse) {
        let Mouse { x, y, button, action, .. } = *mouse;
        let moved = (x, y) != (self.mouse_x, self.mouse_y);
        (self.mouse_x, self.mouse_y) = (x, y);
        if moved || action != Action::Move {
            self.tooltip = None;
            self.cancel(self.tooltip_timer);
            if action == Action::Move {
                self.tooltip_timer = Some(self.later(TOOLTIP_DELAY, |app| app.tooltip = app.tooltip_at_mouse()));
            }
        }
        if self.view.is_dragging() {
            self.view_mouse(mouse);
            return;
        }
        let press = action == Action::Press;
        if let Some(top) = self.popups.last_mut() {
            if top.popup.area().contains(x, y) {
                let response = top.popup.mouse(mouse);
                self.respond(response);
                return;
            }
            let Some(menu) = top.popup.as_menu().filter(|_| press) else { return };
            let completion = menu.completion;
            self.popups.pop();
            // 菜单之外的左键只用来关闭菜单；补全列表之外的单击照常处理。
            if !completion && button == 0 {
                return;
            }
        }
        if press
            && button == 0
            && let Some(hot) = self.hots.iter().find(|hot| hot.contains(x, y)).cloned()
        {
            if self.focus == Focus::Filter && !self.is_on_filter(x, y) {
                self.set_focus(Focus::Log);
            }
            (hot.command)(self);
        } else if self.is_on_filter(x, y) {
            if button == 0 && (press || (action == Action::Drag && self.focus == Focus::Filter)) {
                self.set_focus(Focus::Filter);
                self.filter_field.click(x - self.filter_x, !press);
            }
        } else if self.view.area.contains(x, y) {
            if press {
                self.set_focus(Focus::Log);
            }
            self.view_mouse(mouse);
        }
    }

    fn view_mouse(&mut self, mouse: &Mouse) {
        if let Some(request) = self.view.mouse(mouse) {
            self.fulfil(request);
        }
    }

    /// 执行日志区要求的操作。
    fn fulfil(&mut self, request: Request) {
        match request {
            Request::Open { link, x, y } => match link.target {
                Target::Url(url) => self.browse(&url),
                Target::Source { file_name, method, line } => self.open_sources(&file_name, &method, line, (x, y)),
            },
            Request::ToggleFilter(term) => self.toggle_filter(&term),
            Request::ShowMenu { x, y } => self.show_menu(x, y),
        }
    }

    pub(super) fn go_to_frame(&mut self, forward: bool) {
        if let Some(request) = self.view.go_to_frame(forward) {
            self.fulfil(request);
        }
    }

    fn is_on_filter(&self, x: i32, y: i32) -> bool {
        y == self.filter_y && (self.filter_x..self.filter_x + self.filter_width).contains(&x)
    }

    fn tooltip_at_mouse(&self) -> Option<String> {
        let (x, y) = (self.mouse_x, self.mouse_y);
        if let Some(top) = self.popups.last() {
            return top.popup.tooltip(x, y);
        }
        if let Some(hot) = self.hots.iter().find(|hot| hot.contains(x, y)) {
            return hot.tooltip.clone();
        }
        if self.is_on_filter(x, y) {
            let filter = self.parser.parse(self.filter_field.text(), self.state.match_case)?;
            let description = filter.at(self.filter_field.offset_at(x - self.filter_x))?.description();
            return Some(description).filter(|text| !text.is_empty());
        }
        self.view.hint_at_mouse(x, y).filter(|hint| hint.cut).map(|hint| hint.name)
    }

    // ---- 查找 ----

    fn open_find(&mut self) {
        let selection = if self.view.has_selection() { self.view.single_line() } else { None };
        self.find.open = true;
        self.set_focus(Focus::Find);
        if let Some(selection) = selection {
            self.find.field.set(&selection);
        }
        self.find.field.select_all();
        self.search();
    }

    pub(super) fn close_find(&mut self) {
        self.find.open = false;
        self.view.search(None);
        self.set_focus(Focus::Log);
    }

    pub(super) fn search(&mut self) {
        self.find.field.take_changed();
        let text = self.find.field.text();
        // 输入过程中的表达式可能还不完整。
        let pattern = match self.find.regex {
            _ if text.is_empty() => None,
            true => Pattern::compile(text, self.find.match_case),
            false => Pattern::literal(text, self.find.match_case),
        };
        self.view.search(pattern.as_ref());
        self.find.version = Some(self.view.document.version());
    }

    pub(super) fn go_to_match(&mut self, forward: bool) {
        self.view.go_to_match(forward);
    }

    fn find_key(&mut self, key: &Key) {
        match key.name {
            KeyName::Esc => self.close_find(),
            KeyName::Tab => self.set_focus(Focus::Log),
            KeyName::Enter | KeyName::Down => self.go_to_match(!key.shift()),
            KeyName::Up => self.go_to_match(false),
            _ => {
                self.find.field.key(key);
            }
        }
    }
}
