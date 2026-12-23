//! 设备、过滤历史、视图与右键菜单。

use std::rc::Rc;
use std::time::Duration;

use super::draw::{FILTER_INSET, TOOLBAR_WIDTH};
use super::{App, Ignored};
use crate::device::Device;
use crate::logcat::dialogs;
use crate::logcat::embedded::Embedded;
use crate::logcat::filter_parser::without_name;
use crate::logcat::log_view::HintKind;
use crate::logcat::message::Proc;
use crate::logcat::popups::{Item, Menu};
use crate::logcat::stack_traces;
use crate::ui::icon::Icon;
use crate::util::regex;

/// 设备菜单中未运行的模拟器右侧的文字，选择后启动它。
const START: &str = "Start";

impl App {
    pub(super) fn show_devices(&mut self, x: i32, y: i32, width: i32) {
        let mut items = Vec::new();
        for device in &self.devices {
            let same_name = self.devices.iter().filter(|other| other.is_file() && other.name == device.name).count();
            let title = match device.file() {
                Some(file) if same_name > 1 => file.display().to_string(),
                _ => device.title(),
            };
            let chosen = device.clone();
            let can_start = !device.online && self.emulator.is_some() && device.avd.is_some() && !self.is_starting(device);
            let mut item = Item::new(title, move |app| {
                if can_start {
                    app.start_emulator(chosen);
                } else if !app.is_selected(&chosen) {
                    app.select(chosen);
                }
            });
            item.suffix = format!("{}{}", device.version(), self.mark(device));
            if can_start {
                item.detail = String::from(START);
            }
            if (device.is_file() || !device.online) && !self.is_starting(device) {
                let device = device.clone();
                item.on_delete = Some(Box::new(move |app| app.remove_device(&device)));
            }
            items.push(item);
        }
        if items.is_empty() {
            items.push(Item::note("No connected devices"));
        }
        let stopped = self.stopped_emulators();
        if !stopped.is_empty() {
            items.push(Item::separator());
        }
        for device in stopped {
            let (title, version) = (device.title(), device.version());
            let mut item = Item::new(title, move |app| app.start_emulator(device)).detail(START);
            item.suffix = version;
            items.push(item);
        }
        let mut menu = Menu::new(x, y, items);
        menu.min_width = width;
        menu.selected = self.devices.iter().position(|device| self.is_selected(device));
        self.open_from(Icon::Chevron, Box::new(menu));
    }

    pub(super) fn show_history(&mut self) {
        self.close_completion();
        self.add_to_history();
        self.state.load_shared();
        let all = self.state.saved_filters();
        let name = |text: &String| self.parser.parse(text, self.state.match_case)?.name().map(str::to_owned);
        let names: Vec<Option<String>> = all.iter().map(name).collect();
        let favorites = self.state.favorites.len();
        let mut menu = Menu::new(self.filter_x - FILTER_INSET, self.filter_y + 1, Vec::new());
        let mut counted = Vec::new();
        for (i, (text, name)) in all.into_iter().zip(&names).enumerate() {
            if i == favorites && i > 0 {
                menu.items.push(Item::separator());
            }
            let chosen = text.clone();
            let mut item = Item::new(name.clone().unwrap_or_else(|| text.clone()), move |app| app.filter_field.set(&chosen));
            if name.is_some() {
                let rest = without_name(&text);
                item.bold = true;
                if names.iter().filter(|other| *other == name).count() > 1 {
                    item.suffix = format!(": {rest}");
                }
                item.tooltip = Some(rest);
            }
            item.id = self.next_id();
            item.starred = Some(i < favorites);
            let starred = text.clone();
            item.on_star = Some(Rc::new(move |app, on| app.state.set_favorite(&starred, on)));
            let deleted = text.clone();
            item.on_delete = Some(Box::new(move |app| {
                app.state.delete_history(&deleted);
                if app.filter_field.text() == deleted {
                    app.filter_field.set("");
                }
            }));
            if text == self.filter_field.text() {
                menu.selected = Some(menu.items.len());
            }
            counted.push((item.id, text));
            menu.items.push(item);
        }
        if menu.items.is_empty() {
            return;
        }
        self.open_from(Icon::History, Box::new(menu));
        self.count_matches(counted);
    }

    /// 统计各过滤条件的匹配数，逐条统计可能较慢，在后台进行。
    fn count_matches(&self, filters: Vec<(u64, String)>) {
        let messages: Vec<_> = self.backlog.iter().cloned().collect();
        let parser = self.parser.clone();
        let match_case = self.state.match_case;
        let (tags, apps) = (self.state.ignored_tags.clone(), self.state.ignored_apps.clone());
        self.background(move |poster| {
            let ignored = Ignored { tags: &tags, apps: &apps };
            for (id, text) in filters {
                let mut filter = parser.parse(&text, match_case);
                if let Some(filter) = &mut filter {
                    filter.prepare();
                }
                let matches =
                    |filter: &Option<crate::logcat::filter::Filter>, message| filter.as_ref().is_none_or(|filter| filter.matches(message));
                let shown = messages.iter().filter(|m| !m.is_system() && !ignored.contains(m) && matches(&filter, m)).count();
                poster.post(move |app| {
                    if let Some(item) = app.item_mut(id) {
                        item.detail = shown.to_string();
                    }
                });
            }
        });
    }

    pub(super) fn show_formats(&mut self) {
        let view = |name, compact| Item::new(name, move |app: &mut Self| app.use_view(compact)).checked(self.state.compact_view == compact);
        let items = vec![
            view("Standard View", false),
            view("Compact View", true),
            Item::separator(),
            Item::new("Modify Views", |app| {
                app.state.load_shared();
                let dialog = dialogs::format(&app.state, app.state.compact_view, app.screen.width);
                app.open(dialog);
            })
            .checked(false),
        ];
        let row = self.hots.iter().find(|hot| hot.icon == Some(Icon::Format)).map_or(self.screen.height, |hot| hot.y);
        let mut menu = Menu::beside(TOOLBAR_WIDTH, row, items);
        menu.selected = Some(usize::from(self.state.compact_view));
        self.open_from(Icon::Format, Box::new(menu));
    }

    pub(super) fn show_settings(&mut self) {
        self.state.load_shared();
        let dialog = dialogs::settings(&self.state, self.tags.is_empty());
        self.open(dialog);
    }

    /// `added` 为 `None` 时只编辑现有规则。
    pub fn show_folding(&mut self, added: Option<String>) {
        self.state.load_shared();
        let dialog = dialogs::folding(&self.state, added);
        self.open(dialog);
    }

    /// 日志区的右键菜单。
    pub(super) fn show_menu(&mut self, x: i32, y: i32) {
        let message = self.view.caret_message();
        let messages = self.view.selected_messages();
        let has_selection = self.view.has_selection();
        let mut items = vec![Item::new("Copy", |app| app.terminal.copy(&app.view.selection())).enabled(has_selection).detail("Ctrl+C")];
        if !messages.is_empty() {
            let label = if messages.len() == 1 { "Copy Message Text" } else { "Copy Messages Text" };
            items.push(Item::new(label, move |app| {
                let text: String = messages.iter().map(|m| m.text.replace(stack_traces::EXPANDED_MARKER, "") + "\n").collect();
                app.terminal.copy(&text);
            }));
        }
        items.push(
            Item::new("Search with Google", |app| {
                let url = format!("https://www.google.com/search?q={}", url_encoded(&app.view.selection()));
                app.browse(&url);
            })
            .enabled(has_selection),
        );
        if let Some(line) = self.view.single_line() {
            items.push(Item::new("Fold Lines Like This", move |app| app.show_folding(Some(line.trim().to_owned()))));
        }
        if let Some(region) = self.view.expanded_at_caret() {
            items.push(Item::new("Collapse", move |app| app.view.collapse(&region)));
        }
        if let Some(hint) = self.view.hint_at_caret() {
            let term = hint.term;
            let label = if self.filter_field.text().contains(&term) {
                format!("Remove \"{term}\" from Filter")
            } else {
                format!("Add \"{term}\" to Filter")
            };
            let valid = self.toggled(&term).is_some();
            items.push(Item::new(label, move |app| app.toggle_filter(&term)).enabled(valid));
            let name = hint.name;
            match hint.kind {
                HintKind::Tag => items.push(Item::new(format!("Ignore Tag \"{name}\""), move |app| {
                    app.ignore(|state| state.ignored_tags.insert(name));
                })),
                HintKind::App => items.push(Item::new(format!("Ignore App \"{name}\""), move |app| {
                    app.ignore(|state| state.ignored_apps.insert(name));
                })),
                HintKind::Level => {}
            }
        }
        if let Some(embedded) = message.as_ref().and_then(|message| Embedded::find(&message.text)) {
            let label = format!("Create a Scratch File from {}", embedded.language);
            items.push(Item::new(label, move |app| app.create_scratch(&embedded)));
        }
        items.push(Item::separator());
        if let (Some(message), Some(device)) = (message.filter(|message| !message.is_system()), self.connected.clone()) {
            self.add_terminate_items(&mut items, device, &message.proc);
        }
        items.push(Item::new("Clear Logcat", Self::clear_logcat).enabled(self.can_clear()));
        self.open(Box::new(Menu::new(x, y, items)));
    }

    fn ignore(&mut self, edit: impl FnOnce(&mut crate::logcat::state::State) -> bool) {
        self.state.update_shared(|state| {
            edit(state);
        });
        self.reload();
    }

    fn add_terminate_items(&mut self, items: &mut Vec<Item>, device: Device, proc: &Proc) {
        let names = proc.names();
        let app_id = names.application_id.to_string();
        let known = names.resolved && app_id != "system_process" && regex!(r"^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$").is_match(&app_id);
        let enabled = known && self.debuggable.as_deref() == Some(&*app_id);
        let pid = proc.pid.to_string();
        let mut commands = vec![
            ("Force stop application", "Force stop application failed", vec!["am", "force-stop", &app_id]),
            ("Kill process", "Kill process failed", vec!["run-as", &app_id, "kill", "-9", &pid]),
        ];
        if device.sdk() >= 26 {
            commands.push(("Crash application", "Crash application failed", vec!["am", "crash", &app_id]));
        }
        let mut ids = Vec::new();
        for (label, error, command) in commands {
            let command: Vec<String> = command.into_iter().map(str::to_owned).collect();
            let device = device.clone();
            let mut item = Item::new(label, move |app| app.terminate(&device, error, command)).enabled(enabled);
            item.id = self.next_id();
            ids.push(item.id);
            items.push(item);
        }
        items.push(Item::separator());
        let (true, Some(adb), Some(serial)) = (known, self.adb.clone(), device.serial().map(str::to_owned)) else { return };
        // 与 Android Studio 一致，只对可调试的应用启用；run-as 对其他应用会失败。
        self.background(move |poster| {
            let allowed = adb.run(Duration::from_secs(3), &["-s", &serial, "shell", "run-as", &app_id, "true"]).is_ok();
            poster.post(move |app| {
                app.debuggable = allowed.then_some(app_id);
                for id in ids {
                    if let Some(item) = app.item_mut(id) {
                        item.disabled = !allowed;
                    }
                }
            });
        });
    }
}

/// 按表单的规则编码。
fn url_encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => out.push(byte.into()),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::url_encoded;

    #[test]
    fn encodes_query() {
        assert_eq!(url_encoded("a b&c=中"), "a+b%26c%3D%E4%B8%AD");
    }
}
