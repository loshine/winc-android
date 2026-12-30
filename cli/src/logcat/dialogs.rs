//! 各个对话框的内容，布局与文字同 Android Studio。

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};

use chrono::NaiveDate;

use crate::logcat::app::App;
use crate::logcat::document::Document;
use crate::logcat::format::{Format, MIN_WIDTH};
use crate::logcat::log_painter::{LogPainter, Place};
use crate::logcat::message::{LogLevel, Message, Names, Proc};
use crate::logcat::popups::Dialog;
use crate::logcat::popups::{Popup, Response, Task};
use crate::logcat::state::{MAX_BUFFER, State};
use crate::logcat::time;
use crate::ui::popup::SIDE;
use crate::ui::screen::Screen;
use crate::ui::text_field::TextField;
use crate::ui::theme::{self, Theme};
use crate::ui::width;

const MAX_COLUMN: usize = 120;
const MIN_FORMAT_WIDTH: i32 = 90;
/// 足以在一行内预览标准视图。
const MAX_FORMAT_WIDTH: i32 = 134;
const PREVIEW_ROWS: i32 = 10;
const MAX_BUFFER_KB: usize = MAX_BUFFER / 1024;
/// 超过后提示可能变慢，与 IntelliJ 平台默认的文件大小限制一致。
const LARGE_BUFFER_KB: usize = 20 * 1024;

pub fn confirm(title: &'static str, message: &str, on_yes: impl FnOnce(&mut App) + 'static) -> Box<Popup> {
    let lines: Vec<String> = message.lines().map(str::to_owned).collect();
    let width = lines.iter().map(|line| width::of(line)).max().unwrap_or(0).clamp(40, 100);
    let count = lines.len() as i32;
    let mut dialog = Dialog::new(title, width, count + 2, Some(Box::new(on_yes) as Task));
    dialog.paint(0, 0, move |_, screen, theme, x, y| {
        for (line, y) in lines.iter().zip(y..) {
            screen.put(x, y, &width::fit(line, width), theme::DEFAULT, theme.popup);
        }
    });
    dialog.default_button(width - 17, count + 1, "Yes", |on_yes| Response { close: true, task: on_yes.take(), ..Response::default() });
    dialog.focus_last();
    dialog.button(width - 8, count + 1, "No", |_| Response::close());
    Box::new(dialog)
}

/// 对话框编辑的是副本，确定或应用时才交出。
struct FormatModel {
    /// 依次为 Standard 与 Compact 视图。
    formats: [Format; 2],
    current: usize,
    default_view: usize,
    changed: bool,
}

impl FormatModel {
    fn format(&self) -> &Format {
        &self.formats[self.current]
    }

    fn edit(&mut self) -> &mut Format {
        self.changed = true;
        &mut self.formats[self.current]
    }

    fn apply(&mut self) -> impl FnOnce(&mut App) + use<> {
        self.changed = false;
        let [standard, compact] = self.formats.clone();
        let compact_by_default = self.default_view == 1;
        move |app| app.apply_formats(standard, compact, compact_by_default)
    }
}

pub fn format(state: &State, compact: bool, screen_width: i32) -> Box<Popup> {
    let width = (screen_width - 2 * SIDE).clamp(MIN_FORMAT_WIDTH, MAX_FORMAT_WIDTH);
    let mut dialog = Dialog::new(
        "Logcat Format",
        width,
        28,
        FormatModel {
            formats: [state.standard.clone(), state.compact.clone()],
            current: usize::from(compact),
            default_view: usize::from(state.compact_by_default),
            changed: false,
        },
    );
    let columns = (MIN_WIDTH, MAX_COLUMN);
    dialog.label(0, 0, "View");
    dialog.choice(6, 0, &["Standard", "Compact"], |m| m.current, |m, i| m.current = i);
    dialog.focus_last();
    dialog.check(
        30,
        0,
        "Use as default view for new windows",
        |m| m.default_view == m.current,
        |m, on| {
            m.default_view = if on { m.current } else { 1 - m.current };
            m.changed = true;
        },
    );
    dialog.link(72, 0, "Restore default", |m| *m.edit() = if m.current == 0 { Format::standard() } else { Format::compact() });

    let left = 0;
    dialog.heading(left, 2, "Timestamp");
    dialog.check(left, 3, "Show timestamp", |m| m.format().timestamp, |m, on| m.edit().timestamp = on);
    dialog.label(left + 4, 4, "Format:").when(|m| m.format().timestamp);
    dialog
        .choice(left + 12, 4, &["Datetime", "Time"], |m| usize::from(!m.format().date), |m, i| m.edit().date = i == 0)
        .when(|m| m.format().timestamp);

    dialog.heading(left, 6, "Tag");
    dialog.check(left, 7, "Show tag", |m| m.format().tag, |m, on| m.edit().tag = on);
    dialog.label(left + 4, 8, "Tag column width:").when(|m| m.format().tag);
    dialog.number(left + 29, 8, columns, |m| m.format().tag_width, |m, n| m.edit().tag_width = n).when(|m| m.format().tag);
    dialog
        .check(left + 4, 9, "Show repeated tags", |m| m.format().tag_repeated, |m, on| m.edit().tag_repeated = on)
        .when(|m| m.format().tag);
    dialog.check(left + 4, 10, "Colorize", |m| m.format().tag_color, |m, on| m.edit().tag_color = on).when(|m| m.format().tag);

    dialog.heading(left, 12, "Level");
    dialog.check(left, 13, "Show level", |m| m.format().level, |m, on| m.edit().level = on);

    let right = 48;
    dialog.heading(right, 2, "Process ID");
    dialog.check(right, 3, "Show process id", |m| m.format().pid, |m, on| m.edit().pid = on);
    dialog.check(right + 4, 4, "Include thread id", |m| m.format().tid, |m, on| m.edit().tid = on).when(|m| m.format().pid);

    dialog.heading(right, 6, "Package Name");
    dialog.check(right, 7, "Show package name", |m| m.format().app, |m, on| m.edit().app = on);
    dialog.label(right + 4, 8, "Package column width:").when(|m| m.format().app);
    dialog.number(right + 29, 8, columns, |m| m.format().app_width, |m, n| m.edit().app_width = n).when(|m| m.format().app);
    dialog
        .check(right + 4, 9, "Show repeated package names", |m| m.format().app_repeated, |m, on| m.edit().app_repeated = on)
        .when(|m| m.format().app);

    dialog.heading(right, 11, "Process Name");
    dialog.check(right, 12, "Show process name", |m| m.format().process, |m, on| m.edit().process = on);
    dialog.label(right + 4, 13, "Process column width:").when(|m| m.format().process);
    dialog.number(right + 29, 13, columns, |m| m.format().process_width, |m, n| m.edit().process_width = n).when(|m| m.format().process);
    dialog
        .check(right + 4, 14, "Show repeated process names", |m| m.format().process_repeated, |m, on| m.edit().process_repeated = on)
        .when(|m| m.format().process);

    dialog.paint(0, 16, move |m, screen, theme, x, y| preview(screen, theme, m.format(), x, y, width));

    dialog.default_button(width - 29, 27, "OK", |m| Response::close_and_run(m.apply()));
    dialog.button(width - 21, 27, "Cancel", |_| Response::close());
    dialog.button(width - 9, 27, "Apply", |m| Response::run(m.apply())).when(|m| m.changed);
    Box::new(dialog)
}

/// 预览放不下一行时换行显示，让各列都能看到。
fn preview(screen: &mut Screen, theme: &Theme, format: &Format, x: i32, y: i32, width: i32) {
    static SAMPLES: LazyLock<Vec<Arc<Message>>> = LazyLock::new(|| {
        let time = NaiveDate::from_ymd_opt(2021, 10, 4).and_then(|day| day.and_hms_milli_opt(11, 0, 14, 234)).map_or(0, time::to_millis);
        let sample = |level, id, tid, number, text: &str| {
            let names = Names::of_process(&format!("com.example.app{number}:process"), true);
            let tag = format!("ExampleTag{number}");
            Arc::new(Message { level: Some(level), pid: id, tid, proc: Proc::new(id, names), tag, timestamp: time, text: text.to_owned() })
        };
        vec![
            sample(LogLevel::Debug, 27217, 3814, 1, "Sample logcat message 1."),
            sample(LogLevel::Info, 27217, 3814, 1, "Sample logcat message 2."),
            sample(LogLevel::Warn, 24395, 24395, 2, "Sample logcat message 3."),
            sample(LogLevel::Error, 24395, 24395, 2, "Sample logcat multiline\nmessage."),
        ]
    });
    thread_local! {
        static PAINTER: RefCell<LogPainter> = RefCell::default();
    }
    let mut document = Document::default();
    document.set_wrap(width);
    document.append(&SAMPLES, format, false);
    screen.fill(x, y, width, PREVIEW_ROWS, theme::DEFAULT);
    PAINTER.with_borrow_mut(|painter| {
        for row in 0..PREVIEW_ROWS.min(document.row_count()) {
            painter.draw(screen, theme, &document, row, None, Place { x, y: y + row, width, scroll: 0 });
        }
    });
}

struct SettingsModel {
    buffer: TextField,
    tags: TextField,
    apps: TextField,
    recent: bool,
    history: bool,
}

impl SettingsModel {
    fn apply(&mut self) -> impl FnOnce(&mut App) + use<> {
        let buffer = kilobytes(self.buffer.text());
        let tags = words(self.tags.text());
        let apps = words(self.apps.text());
        let (recent, history) = (self.recent, self.history);
        move |app| {
            app.apply_settings(|state| {
                if let Some(buffer) = buffer {
                    state.buffer_size = buffer * 1024;
                }
                state.last_filter_is_default = recent;
                state.history_in_completion = history;
                state.ignored_tags = tags;
                state.ignored_apps = apps;
            });
        }
    }
}

/// `no_values` 表示还没有收到过日志，输入框旁边会说明。
pub fn settings(state: &State, no_values: bool) -> Box<Popup> {
    let width = 100;
    let left = 28;
    let join = |values: &BTreeSet<String>| TextField::new(values.iter().map(String::as_str).collect::<Vec<_>>().join(" "));
    let model = SettingsModel {
        buffer: TextField::new((state.buffer_size / 1024).to_string()),
        tags: join(&state.ignored_tags),
        apps: join(&state.ignored_apps),
        recent: state.last_filter_is_default,
        history: state.history_in_completion,
    };
    let mut dialog = Dialog::new("Logcat", width, 12, model);
    dialog.label(0, 0, "Logcat cycle buffer size:");
    dialog.field(left, 0, 14, |m| &mut m.buffer);
    dialog.focus_last();
    dialog.label(left + 15, 0, "KB");
    dialog.paint(0, 1, |m, screen, theme, x, y| {
        screen.put(x, y, &buffer_warning(m.buffer.text()), theme.error, theme.popup);
    });
    dialog.label(0, 3, "Ignore tags:");
    dialog.field(left, 3, width - left, |m| &mut m.tags);
    dialog.label(0, 5, "Ignore apps:");
    dialog.field(left, 5, width - left, |m| &mut m.apps);
    let note = if no_values { "No tags received yet. Separate values with spaces." } else { "Separate values with spaces." };
    dialog.paint(left, 6, move |_, screen, theme, x, y| {
        screen.put(x, y, note, theme.muted, theme.popup);
    });
    dialog.check(0, 8, "Start new projects with the most-recently-used filter", |m| m.recent, |m, on| m.recent = on);
    dialog.check(0, 9, "Add filters from history to autocomplete", |m| m.history, |m, on| m.history = on);

    let valid = |m: &SettingsModel| kilobytes(m.buffer.text()).is_some();
    dialog.button(0, 11, "Console Folding…", |_| Response::run(|app| app.show_folding(None)));
    dialog.default_button(width - 29, 11, "OK", |m| Response::close_and_run(m.apply())).when(valid);
    dialog.button(width - 21, 11, "Cancel", |_| Response::close());
    dialog.button(width - 9, 11, "Apply", |m| Response::run(m.apply())).when(valid);
    Box::new(dialog)
}

/// 对应设置里的 Editor › General › Console：每行一条，留空即删除。`added` 是待加入的一条。
pub fn folding(state: &State, added: Option<String>) -> Box<Popup> {
    let width = 90;
    let mut patterns = state.foldings.clone();
    let mut focus = 0;
    if let Some(added) = added {
        focus = patterns.iter().position(|pattern| *pattern == added).unwrap_or(patterns.len());
        if focus == patterns.len() {
            patterns.push(added);
        }
    }
    let count = (patterns.len() + 2).max(6);
    patterns.resize(count, String::new());
    let rows = count as i32;
    let mut dialog = Dialog::new("Console", width, rows + 4, patterns.into_iter().map(TextField::new).collect::<Vec<_>>());
    dialog.label(0, 0, "Fold console lines that contain:");
    for i in 0..count {
        dialog.field(0, 2 + i as i32, width, move |fields| &mut fields[i]);
        if i == focus {
            dialog.focus_last();
        }
    }
    dialog.default_button(width - 17, rows + 3, "OK", |fields| {
        let mut foldings: Vec<String> = Vec::new();
        for text in fields.iter().map(TextField::text) {
            if !text.trim().is_empty() && !foldings.iter().any(|other| other == text) {
                foldings.push(text.to_owned());
            }
        }
        Response::close_and_run(move |app| app.apply_foldings(foldings))
    });
    dialog.button(width - 10, rows + 3, "Cancel", |_| Response::close());
    Box::new(dialog)
}

fn words(text: &str) -> BTreeSet<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

/// 无效时返回 `None`。
fn kilobytes(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|value| (1..=MAX_BUFFER_KB).contains(value))
}

fn buffer_warning(text: &str) -> String {
    match kilobytes(text) {
        None => format!("Invalid. Please enter an integer between 1 and {MAX_BUFFER_KB} (1KB-{}MB)", MAX_BUFFER_KB / 1024),
        Some(value) if value > LARGE_BUFFER_KB => String::from("Warning: large buffer size can cause performance degradation"),
        Some(_) => String::new(),
    }
}
