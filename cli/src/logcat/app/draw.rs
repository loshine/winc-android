//! 绘制主界面。

use std::rc::Rc;

use super::{App, Command, Focus, Hot, Notification};
use crate::adb;
use crate::device::Device;
use crate::logcat::MINE;
use crate::logcat::filter_lexer;
use crate::logcat::filter_parser;
use crate::logcat::popups::{Item, Menu};
use crate::ui::icon::Icon;
use crate::ui::images::Style;
use crate::ui::popup::{Area, draw_frame};
use crate::ui::screen::{self, Screen};
use crate::ui::text_field::Span;
use crate::ui::theme::{self, Color, Theme};
use crate::ui::width;
use crate::util::round;

/// 工具栏占的列数，含与日志之间的间距。
pub const TOOLBAR_WIDTH: i32 = 5;
/// 输入框与工具栏按钮的高度，以行为单位。
const CONTROL_HEIGHT: f64 = 1.7;
const TOOL_BUTTON_HEIGHT: f64 = 1.75;
/// 输入框中的按钮与上下边框的间距之和。
const INNER_BUTTON_MARGIN: f64 = 0.4;
/// 工具栏每个按钮占的行数，在此范围内随窗口高度变化，放不下的按钮收进菜单。
const MIN_TOOL_STEP: f64 = 1.2;
const MAX_TOOL_STEP: f64 = 2.5;
/// 工具栏按钮的底板最多占其所在高度的比例，其余是间距。
const TOOL_BUTTON_RATIO: f64 = 0.9;
const SEPARATOR_HEIGHT: f64 = 0.4;
/// 输入框下方留有间距时，工具栏比日志高出的行数。
const TOOLBAR_RISE: f64 = 0.4;
/// 高度不小于此值时，设备与过滤框四周留出间距。
const ROOMY_ROWS: i32 = 14;
/// 过滤框左侧历史按钮占的列数。
pub const FILTER_INSET: i32 = 5;
/// 宽度不小于此值时设备与过滤框在同一行。
const WIDE_COLUMNS: i32 = 90;
const HELP_URL: &str = "https://d.android.com/r/studio-ui/logcat/help";

/// 按钮的内容。
struct Button {
    icon: Icon,
    tooltip: String,
    fore: Color,
    back: Color,
    toggled: bool,
}

/// 工具栏的按钮。
#[derive(Clone)]
struct Tool {
    icon: Icon,
    tooltip: String,
    enabled: bool,
    toggled: bool,
    command: fn(&mut App),
}

fn tool(icon: Icon, tooltip: impl Into<String>, enabled: bool, toggled: bool, command: fn(&mut App)) -> Option<Tool> {
    Some(Tool { icon, tooltip: tooltip.into(), enabled, toggled, command })
}

impl App {
    pub(super) fn draw(&mut self) {
        let theme = self.theme.get_or_insert_with(|| Rc::new(Theme::new(&self.colors))).clone();
        let theme = &*theme;
        self.screen.begin();
        self.hots.clear();
        let top = self.header_rows();
        let button = self.draw_toolbar(theme, top);
        self.draw_header(theme, button);
        let mut row = self.draw_banners(theme, top);
        if self.find.open {
            row = self.draw_find(theme, row);
        }
        let (width, height) = (self.screen.width, self.screen.height);
        self.view.area = Area { x: TOOLBAR_WIDTH, y: row, width: (width - TOOLBAR_WIDTH).max(1), height: (height - row).max(1) };
        self.view.set_wrap(self.state.soft_wrap);
        if self.find.open && self.find.version != Some(self.view.document.version()) {
            self.search();
        }
        self.view.draw(&mut self.screen, theme, self.focus == Focus::Log && self.popups.is_empty());
        if let Some(notification) = self.notification.clone() {
            self.draw_notification(theme, &notification);
        }
        for open in &mut self.popups {
            open.popup.layout(&self.screen);
            open.popup.draw(&mut self.screen, theme);
        }
        self.draw_tooltip(theme);
        self.terminal.write(&self.screen.render());
    }

    fn hot(&mut self, (x, y, width, height): (i32, i32, i32, i32), command: impl Fn(&mut Self) + 'static) {
        self.hots.push(Hot { x, y, width, height, icon: None, tooltip: None, command: Rc::new(command) });
    }

    fn is_hovered(&self, (x, y, width, height): (i32, i32, i32, i32)) -> bool {
        self.popups.is_empty() && Area { x, y, width, height }.contains(self.mouse_x, self.mouse_y)
    }

    /// 由 `icon` 按钮打开的弹窗是否正在显示。
    fn is_open(&self, icon: Icon) -> bool {
        self.popups.iter().any(|open| open.anchor == Some(icon))
    }

    /// 设备与过滤框占的行数。
    fn header_rows(&self) -> i32 {
        match (self.screen.height >= ROOMY_ROWS, self.screen.width >= WIDE_COLUMNS) {
            (true, true) => 3,
            (true, false) => 5,
            (false, true) => 1,
            (false, false) => 2,
        }
    }

    /// 画设备与过滤框，`button` 是工具栏按钮底板的高度。
    fn draw_header(&mut self, theme: &Theme, button: f64) {
        let (columns, wide) = (self.screen.width, self.screen.width >= WIDE_COLUMNS);
        let roomy = self.screen.height >= ROOMY_ROWS;
        let margin = i32::from(roomy);
        let step = if roomy { 2 } else { 1 };
        let height = if roomy { CONTROL_HEIGHT } else { 1.0 };
        let button = if roomy { button.min(height - INNER_BUTTON_MARGIN) } else { height };
        let text_width = self.selected.as_ref().map_or_else(
            || width::of(NO_DEVICES),
            |device| width::of(&device.title()) + width::of(&device.version()) + width::of(self.mark(device)),
        );
        let combo = if wide { (text_width + 5).min(62.min(columns * 45 / 100)) } else { columns - 1 };
        // 终端本身已有内边距，左侧不再留空。
        self.draw_combo(theme, (0, margin, combo), height);
        let left = if wide { combo + 1 } else { 0 };
        let row = if wide { margin } else { margin + step };
        let mut right = columns - 1;
        if wide {
            right -= 3;
            let help = Button { icon: Icon::Help, tooltip: "Help".into(), fore: theme.icon, back: theme::DEFAULT, toggled: false };
            self.button(theme, (right.into(), row, 3.0), button, help, |app| app.browse(HELP_URL));
            right -= 1;
        }
        self.draw_filter(theme, (left, row, right - left), height, button);
    }

    /// 画以第 `y` 行为中心的输入框外框，返回文字的背景色。
    fn draw_control(&mut self, (x, y, width): (i32, i32, i32), height: f64, style: Style) -> Color {
        self.screen.panel(x.into(), f64::from(y) + (1.0 - height) / 2.0, width.into(), height, style)
    }

    /// 设备名称后的状态。
    pub(super) fn mark(&self, device: &Device) -> &'static str {
        if self.is_starting(device) { " [STARTING]" } else { device.offline_mark() }
    }

    fn draw_combo(&mut self, theme: &Theme, (x, y, width): (i32, i32, i32), height: f64) {
        self.hot((x, y, width, 1), move |app| app.show_devices(x, y + 1, width));
        let style = if self.is_open(Icon::Chevron) {
            theme.focused_control
        } else if self.is_hovered((x, y, width, 1)) {
            theme.hover_control
        } else {
            theme.control
        };
        let back = self.draw_control((x, y, width), height, style);
        let mark = self.selected.as_ref().map_or("", |device| self.mark(device));
        let screen = &mut self.screen;
        let right = x + width - 3;
        screen.icon(right.into(), y.into(), 3.0, 1.0, Icon::Chevron, theme.icon, back);
        screen.clip(right);
        if let Some(device) = &self.selected {
            let end = screen.put(x + 1, y, &device.title(), theme::DEFAULT, back);
            let end = screen.put(end, y, &device.version(), theme.muted, back);
            screen.put_styled(end, y, mark, theme.muted, back, screen::BOLD);
        } else {
            screen.put(x + 1, y, NO_DEVICES, theme.error, back);
        }
        screen.clip(screen.width);
    }

    fn draw_filter(&mut self, theme: &Theme, (x, y, width): (i32, i32, i32), height: f64, inner: f64) {
        let focused = self.focus == Focus::Filter && (self.popups.is_empty() || self.completion().is_some());
        let back = self.draw_control((x, y, width), height, if focused { theme.focused_control } else { theme.control });
        let look = |icon, tooltip: &str, fore, toggled| Button { icon, tooltip: tooltip.to_owned(), fore, back, toggled };
        // 图标带有箭头，比其他的宽，底板多占一列才能与工具栏的一样大。
        let history = look(Icon::History, "Show History", theme.icon, false);
        self.button(theme, (f64::from(x) + 0.5, y, 4.0), inner, history, Self::show_history);
        let mut right = x + width - 1;
        let filled = !self.filter_field.text().is_empty();
        if filled {
            let favorite = self.state.favorites.iter().any(|filter| filter == self.filter_field.text());
            let star = if favorite {
                look(Icon::Favorite, "Remove from favorites", theme.accent, false)
            } else {
                look(Icon::NotFavorite, "Add to Favorites", theme.icon, false)
            };
            right -= 3;
            self.button(theme, (right.into(), y, 3.0), inner, star, move |app| {
                app.state.set_favorite(app.filter_field.text(), !favorite);
            });
            right -= 1;
            self.screen.put_char(right, y, '│', theme.border, back, 0);
        }
        let match_case = self.state.match_case;
        right -= 3;
        self.button(theme, (right.into(), y, 3.0), inner, look(Icon::MatchCase, "Match Case", theme.icon, match_case), move |app| {
            app.state.match_case = !match_case;
            app.state.save_project();
            app.apply_filter();
        });
        if filled {
            right -= 3;
            let clear = look(Icon::Close, "Clear Filter", theme.icon, false);
            self.button(theme, (right.into(), y, 3.0), inner, clear, |app| app.filter_field.set(""));
        }
        self.filter_x = x + FILTER_INSET;
        self.filter_y = y;
        self.filter_width = (right - self.filter_x).max(1);
        let spans = highlight(self.filter_field.text(), theme);
        let place = (self.filter_x, y, self.filter_width);
        self.filter_field.draw_with(&mut self.screen, theme, place, focused, back, &spans, height * 0.75);
    }

    /// 画以第 `y` 行为中心的按钮，`height` 是底板的高度。
    fn button(
        &mut self,
        theme: &Theme,
        (x, y, width): (f64, i32, f64),
        height: f64,
        button: Button,
        command: impl Fn(&mut Self) + 'static,
    ) {
        let Button { icon, tooltip, fore, back, toggled } = button;
        // 只有一半在按钮内的单元格也响应。
        let (left, columns) = (x as i32, (x + width).ceil() as i32 - x as i32);
        let look = Look { pressed: toggled || self.is_open(icon), hovered: self.is_hovered((left, y, columns, 1)) };
        let command: Command = Rc::new(command);
        self.hots.push(Hot { x: left, y, width: columns, height: 1, icon: Some(icon), tooltip: Some(tooltip), command });
        draw_button(&mut self.screen, theme, (x, y.into(), width, 1.0), height, icon, (fore, back), look);
    }

    /// `None` 表示分隔线。
    fn tools(&mut self) -> Vec<Option<Tool>> {
        let is_file = self.selected.as_ref().is_some_and(|device| device.is_file());
        let connected = self.connected.is_some();
        let has_frames = self.has_frames();
        let (icon, pause) = if self.paused { (Icon::Resume, "Resume Logcat") } else { (Icon::Pause, "Pause Logcat") };
        let (restart_icon, restart) = if is_file { (Icon::Refresh, "Reload File") } else { (Icon::Restart, "Restart Logcat") };
        let scroll = "Scroll to the End (clicking on a particular line stops scrolling and keeps that line visible)   Ctrl+G";
        vec![
            tool(Icon::Clear, "Clear Logcat   Ctrl+L", self.can_clear(), false, Self::clear_logcat),
            tool(icon, format!("{pause}   Ctrl+P"), connected, self.paused, Self::toggle_pause),
            tool(restart_icon, format!("{restart}   Ctrl+R"), is_file || connected, false, Self::restart),
            tool(Icon::ScrollToEnd, scroll, true, false, |app| app.view.scroll_to_end()),
            tool(Icon::Up, "Up the Stack Trace", has_frames, false, |app| app.go_to_frame(false)),
            tool(Icon::Down, "Down the Stack Trace", has_frames, false, |app| app.go_to_frame(true)),
            tool(Icon::SoftWrap, "Soft-Wrap   Ctrl+T", true, self.state.soft_wrap, Self::toggle_soft_wrap),
            None,
            tool(Icon::Import, "Import Logs from a File", true, false, Self::import_file),
            tool(Icon::Export, "Export Logs to a File   Ctrl+S", self.can_export(), false, Self::export_file),
            None,
            tool(Icon::Format, "Configure Logcat Formatting Options   Ctrl+O", true, false, Self::show_formats),
            None,
            tool(Icon::Settings, "Settings", true, false, Self::show_settings),
        ]
    }

    /// 画工具栏，返回按钮底板的高度。
    fn draw_toolbar(&mut self, theme: &Theme, top: i32) -> f64 {
        let tools = self.tools();
        let bottom = f64::from(self.screen.height);
        let separators = tools.iter().filter(|tool| tool.is_none()).count();
        // 分隔线高度固定，其余由按钮平分。不能显示图片时只能按整行排列。
        let images = self.screen.images.available();
        let separator = if images { SEPARATOR_HEIGHT } else { 1.0 };
        let least = if images { MIN_TOOL_STEP } else { 1.0 };
        let top = f64::from(top) - if images && self.screen.height >= ROOMY_ROWS { TOOLBAR_RISE } else { 0.0 };
        let share = (bottom - top - separators as f64 * separator) / (tools.len() - separators) as f64;
        // 略减一点，避免累加的误差使最后一个按钮超出屏幕。
        let step = match images {
            true => (share - 1e-6).min(MAX_TOOL_STEP).max(least),
            false if share >= 2.0 => 2.0,
            false => 1.0,
        };
        let mut row = top;
        for (i, tool) in tools.iter().enumerate() {
            // 留出“更多”按钮的位置。
            let extra = if tool.is_none() { separator } else { 0.0 };
            if share < least && row + extra + 2.0 * step > bottom {
                let rest: Vec<Tool> = tools[i..].iter().flatten().cloned().collect();
                let at = round(row);
                self.draw_tool(theme, (row, step), (Icon::More, "More"), (true, false), move |app| {
                    let items = rest.iter().map(|tool| Item::new(tool.tooltip.as_str(), tool.command).enabled(tool.enabled));
                    let menu = Menu::beside(TOOLBAR_WIDTH, at, items.collect());
                    app.open_from(Icon::More, Box::new(menu));
                });
                break;
            }
            match tool {
                None => {
                    self.screen.line(0, row, separator, self.tool_size(step).0, theme.border, theme::DEFAULT);
                    row += separator;
                }
                Some(tool) => {
                    let command = tool.command;
                    let command = move |app: &mut Self| command(app);
                    self.draw_tool(theme, (row, step), (tool.icon, &tool.tooltip), (tool.enabled, tool.toggled), command);
                    row += step;
                }
            }
        }
        self.tool_size(step).1
    }

    /// 工具栏按钮底板的宽（列）与高（行）。
    fn tool_size(&self, step: f64) -> (f64, f64) {
        let height = TOOL_BUTTON_HEIGHT.min(step * TOOL_BUTTON_RATIO);
        let width = if self.screen.images.available() { self.screen.images.columns(height) } else { 3.0 };
        (width.min(f64::from(TOOLBAR_WIDTH)), height)
    }

    fn draw_tool(
        &mut self,
        theme: &Theme,
        (row, step): (f64, f64),
        (icon, tooltip): (Icon, &str),
        (enabled, toggled): (bool, bool),
        command: impl Fn(&mut Self) + 'static,
    ) {
        let first = round(row);
        let height = round(row + step) - first;
        let area = (0, first, TOOLBAR_WIDTH, height);
        let look = Look { pressed: toggled || self.is_open(icon), hovered: enabled && self.is_hovered(area) };
        let command: Command = if enabled { Rc::new(command) } else { Rc::new(|_| {}) };
        let tooltip = Some(tooltip.to_owned());
        self.hots.push(Hot { x: 0, y: first, width: TOOLBAR_WIDTH, height, icon: Some(icon), tooltip, command });
        let fore = match icon {
            _ if !enabled => theme.border,
            Icon::Resume => theme.user_input,
            _ => theme.icon,
        };
        // 底板与设备框、分隔线左对齐。
        let (width, size) = self.tool_size(step);
        draw_button(&mut self.screen, theme, (0.0, row, width, step), size, icon, (fore, theme::DEFAULT), look);
    }

    fn draw_banners(&mut self, theme: &Theme, mut row: i32) -> i32 {
        let filter = self.filter_field.text();
        let missing_ids = self.project.is_android() && filter.contains(MINE) && self.project.application_ids().is_empty();
        let missing_logs = self.view.is_empty() && !self.backlog.is_empty() && !missing_ids && !filter.is_empty();
        if self.adb.is_none() {
            row = self.draw_banner(theme, row, adb::NOT_FOUND, None);
        }
        if missing_logs {
            let clear: Command = Rc::new(|app| app.filter_field.set(""));
            row = self.draw_banner(theme, row, "All logs entries are hidden by the filter", Some(("Clear filter", clear)));
        }
        if missing_ids {
            row = if self.syncing {
                self.draw_banner(theme, row, "Syncing the project with Gradle…", None)
            } else {
                let text = "Could not detect project package names. Is the project synced?";
                self.draw_banner(theme, row, text, Some(("Sync now", Rc::new(Self::sync_project))))
            };
        }
        if self.paused {
            row = self.draw_banner(theme, row, "Logcat is paused", None);
        }
        row
    }

    fn draw_banner(&mut self, theme: &Theme, row: i32, text: &str, action: Option<(&str, Command)>) -> i32 {
        let screen = &mut self.screen;
        screen.fill(TOOLBAR_WIDTH, row, screen.width - TOOLBAR_WIDTH, 1, theme.banner);
        let end = screen.put(TOOLBAR_WIDTH, row, " ⚠ ", theme.accent, theme.banner);
        let end = screen.put(end, row, text, theme::DEFAULT, theme.banner);
        if let Some((label, command)) = action {
            let width = width::of(label);
            let left = (end + 2).max(screen.width - width - 2);
            screen.put_styled(left, row, label, theme.link, theme.banner, screen::UNDERLINE);
            self.hots.push(Hot { x: left, y: row, width, height: 1, icon: None, tooltip: None, command });
        }
        row + 1
    }

    fn draw_notification(&mut self, theme: &Theme, notification: &Notification) {
        // 左右各留一列，边框与内边距占四列。
        let room = self.screen.width - 2;
        let mut lines = width::wrap(&notification.text, room - 4);
        // 放不下时省略后面的，下方留一行，边框占两行。
        let most = (self.screen.height - 3 - i32::from(!notification.links.is_empty())).max(0) as usize;
        if lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                *last = width::fit(&format!("{}…", last.trim_end_matches('…')), room - 4);
            }
        }
        let links: i32 = notification.links.iter().map(|(label, _)| width::of(label) + 3).sum();
        let longest = lines.iter().map(|line| width::of(line)).max().unwrap_or(0);
        let width = room.min(links.max(longest) + 6);
        let height = lines.len() as i32 + i32::from(links > 0) + 2;
        let left = self.screen.width - width - 1;
        let top = self.screen.height - height - 1;
        if left < 0 || top < 0 {
            return;
        }
        let area = Area { x: left, y: top, width, height };
        draw_frame(&mut self.screen, theme, area, None);
        let fore = if notification.error { theme.error } else { theme::DEFAULT };
        for (line, y) in lines.iter().zip(top + 1..) {
            self.screen.put(left + 2, y, &width::fit(line, width - 4), fore, theme.popup);
        }
        // 先登记的区域优先，框内其余部分不响应下面的内容。
        let mut own = Vec::new();
        let mut hot = |(x, y, width, height), command| own.push(Hot { x, y, width, height, icon: None, tooltip: None, command });
        let mut column = left + 2;
        for (label, command) in &notification.links {
            let command = command.clone();
            let row = top + height - 2;
            let open: Command = Rc::new(move |app: &mut Self| {
                app.notification = None;
                command(app);
            });
            hot((column, row, width::of(label), 1), open);
            column = self.screen.put_styled(column, row, label, theme.link, theme.popup, screen::UNDERLINE) + 3;
        }
        hot((left, top, width, height), Rc::new(|app| app.notification = None));
        self.hots.splice(0..0, own);
    }

    fn draw_tooltip(&mut self, theme: &Theme) {
        let Some(tooltip) = &self.tooltip else { return };
        // 工具栏的提示显示在按钮右侧，不挡住其他按钮。
        let on_toolbar = self.popups.is_empty() && self.mouse_x < TOOLBAR_WIDTH && self.mouse_y > self.filter_y;
        let left = if on_toolbar { TOOLBAR_WIDTH } else { 0 };
        let screen = &mut self.screen;
        let width = (screen.width - left).min(width::of(tooltip) + 2);
        let (x, y) = if on_toolbar {
            (left, self.mouse_y)
        } else {
            // 不盖住输入框的下边框。
            let gap = if self.mouse_y == self.filter_y && screen.height >= ROOMY_ROWS { 2 } else { 1 };
            let y = if self.mouse_y + gap < screen.height { self.mouse_y + gap } else { self.mouse_y - 1 };
            ((self.mouse_x + 1).min(screen.width - width).max(0), y)
        };
        screen.put(x, y, &format!(" {} ", width::fit(tooltip, width - 2)), theme::DEFAULT, theme.hover);
    }

    fn has_frames(&mut self) -> bool {
        let version = self.view.document.version();
        match self.frames {
            Some((known, has_frames)) if known == version => has_frames,
            _ => {
                let has_frames = self.view.has_frames();
                self.frames = Some((version, has_frames));
                has_frames
            }
        }
    }

    fn draw_find(&mut self, theme: &Theme, row: i32) -> i32 {
        let field_width = (self.screen.width - TOOLBAR_WIDTH - 40).clamp(10, 50);
        let field_left = TOOLBAR_WIDTH + 1;
        self.hot((field_left, row, field_width, 1), move |app| {
            app.set_focus(Focus::Find);
            app.find.field.click(app.mouse_x - field_left - 1, false);
        });
        let focused = self.focus == Focus::Find && self.popups.is_empty();
        let back = self.screen.row_panel(field_left, row, field_width, if focused { theme.focused_control } else { theme.control });
        self.find.field.draw(&mut self.screen, theme, (field_left + 1, row, field_width - 2), focused, back);
        let look = |icon, tooltip: &str, toggled| Button { icon, tooltip: tooltip.into(), fore: theme.icon, back: theme::DEFAULT, toggled };
        let mut left = field_left + field_width + 1;
        self.button(theme, (f64::from(left), row, 3.0), 1.0, look(Icon::MatchCase, "Match Case", self.find.match_case), |app| {
            app.find.match_case = !app.find.match_case;
            app.search();
        });
        self.button(theme, (f64::from(left + 4), row, 3.0), 1.0, look(Icon::Regex, "Regex", self.find.regex), |app| {
            app.find.regex = !app.find.regex;
            app.search();
        });
        left += 9;
        let count = self.view.painter.matches.len();
        let result = match (count, self.view.match_index()) {
            _ if self.find.field.text().is_empty() => String::new(),
            (0, _) => String::from("0 results"),
            (_, Some(index)) => format!("{}/{count}", index + 1),
            (1, None) => String::from("1 result"),
            (_, None) => format!("{count} results"),
        };
        self.screen.put(left, row, &result, if count == 0 { theme.error } else { theme.muted }, theme::DEFAULT);
        left += 13;
        self.button(theme, (f64::from(left), row, 3.0), 1.0, look(Icon::Up, "Previous Occurrence   Shift+F3", false), |app| {
            app.go_to_match(false)
        });
        self.button(theme, (f64::from(left + 3), row, 3.0), 1.0, look(Icon::Down, "Next Occurrence   F3", false), |app| {
            app.go_to_match(true)
        });
        self.button(theme, (f64::from(left + 6), row, 3.0), 1.0, look(Icon::Close, "Close   Esc", false), Self::close_find);
        row + 1
    }
}

const NO_DEVICES: &str = "No connected devices";

#[derive(Clone, Copy)]
struct Look {
    pressed: bool,
    hovered: bool,
}

/// 在给定区域（列、行、宽、高）正中画按钮：悬停与按下时有圆角底板和边框，平时只有图标。区域内的单元格应已填成背景色。
fn draw_button(
    screen: &mut Screen,
    theme: &Theme,
    (x, y, width, rows): (f64, f64, f64, f64),
    height: f64,
    icon: Icon,
    (fore, mut back): (Color, Color),
    look: Look,
) {
    if look.pressed || look.hovered {
        // 宽度不够时缩小，保持正方形。
        let side = screen.images.columns(height).min(width);
        let height = height * side / screen.images.columns(height);
        let left = x + (width - side) / 2.0;
        let top = y + (rows - height) / 2.0;
        let style = if look.pressed { theme.pressed_button } else { theme.hover_button };
        // 相邻按钮可能共用一行单元格，因此只画底板，不重写单元格，以免抹掉旁边的图标。
        if !screen.plate(left, top, side, height, style) {
            back = screen.panel(left, top, side, height, style);
        }
    }
    screen.icon(x, y, width, rows, icon, fore, back);
}

/// 过滤条件中 `键:值` 的底板，无效的值标红。
fn highlight(text: &str, theme: &Theme) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut key = None;
    for token in filter_lexer::tokenize(text) {
        if token.is_key() {
            key = Some(token);
        } else if token.is_key_value()
            && let Some(key) = key.take()
        {
            let valid = filter_parser::is_valid_value(key.text, token.text);
            let fore = if valid { theme::DEFAULT } else { theme.error };
            spans.push(Span { range: key.start..token.start, fore: theme::DEFAULT, back: theme.chip_back });
            spans.push(Span { range: token.start..token.end(), fore, back: theme.chip_back });
        }
    }
    spans
}
