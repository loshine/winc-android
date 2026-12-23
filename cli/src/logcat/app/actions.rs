//! 工具栏与菜单中的操作。

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::{App, Command, Notification};
use crate::adb;
use crate::desktop;
use crate::device::Device;
use crate::logcat::dialogs;
use crate::logcat::embedded::Embedded;
use crate::logcat::logcat_files;
use crate::logcat::message::Message;
use crate::logcat::popups::FileChooser;
use crate::logcat::popups::{Item, Menu};
use crate::util::file_name;

const NOTIFICATION: Duration = Duration::from_secs(6);

impl App {
    // ---- 工具栏 ----

    pub(super) fn can_clear(&self) -> bool {
        self.connected.is_some() && !self.backlog.is_empty()
    }

    pub(super) fn clear_logcat(&mut self) {
        let (Some(adb), Some(device)) = (self.adb.clone(), self.connected.clone()) else { return };
        self.background(move |poster| {
            let mut warning = None;
            if device.sdk() == 26 {
                warning = Some("WARNING: Logcat was not cleared on the device itself because of a bug in Android 8.0 (Oreo).");
            } else {
                let serial = device.serial().unwrap_or_default();
                match adb.run(Duration::from_secs(2), &["-s", serial, "logcat", "-c"]) {
                    Ok(_) => {}
                    Err(adb::Error::Timeout) => {
                        warning = Some("WARNING: Logcat was not cleared on the device itself because 'logcat -c' timed out.");
                    }
                    Err(e) => crate::log::warn("Failed to clear logcat", e),
                }
            }
            poster.post(move |app| {
                if app.connected.as_ref().is_some_and(|connected| connected.source == device.source) {
                    app.clear_messages();
                    if let Some(warning) = warning {
                        app.on_messages(vec![Message::system(warning)]);
                    }
                }
            });
        });
    }

    pub(super) fn toggle_pause(&mut self) {
        if !self.paused {
            self.session = None;
            self.paused = true;
        } else if let Some(device) = self.connected.clone() {
            self.start(device);
        }
    }

    pub(super) fn restart(&mut self) {
        if let Some(file) = self.selected.clone().filter(Device::is_file) {
            self.load_file(file, false);
        } else if let Some(device) = self.connected.clone() {
            self.start(device);
        }
    }

    pub(super) fn toggle_soft_wrap(&mut self) {
        self.state.soft_wrap = !self.state.soft_wrap;
        self.state.save_project();
        // 续行的缩进与是否软换行有关，需要重新生成。
        self.reload_in_place();
    }

    pub(super) fn use_view(&mut self, compact: bool) {
        self.state.compact_view = compact;
        self.state.save_project();
        self.reload();
    }

    // ---- 右键菜单 ----

    pub(super) fn create_scratch(&mut self, embedded: &Embedded) {
        let result = embedded.save(&self.state_folder.join("scratches")).and_then(|file| desktop::open_file(&file, 0));
        if let Err(e) = result {
            crate::log::warn("Failed to create scratch file", &e);
            self.notify(format!("Failed to create scratch file: {e}"), true, Vec::new());
        }
    }

    pub(super) fn terminate(&mut self, device: &Device, error: &'static str, command: Vec<String>) {
        let (Some(adb), Some(serial)) = (self.adb.clone(), device.serial().map(str::to_owned)) else { return };
        self.background(move |poster| {
            let mut args = vec!["-s", &serial, "shell"];
            args.extend(command.iter().map(String::as_str));
            if let Err(e) = adb.run(Duration::from_secs(5), &args) {
                crate::log::warn(error, e);
                poster.post(move |app| app.notify(error, true, Vec::new()));
            }
        });
    }

    // ---- 链接与通知 ----

    pub(super) fn browse(&mut self, url: &str) {
        if let Err(e) = desktop::browse(url) {
            crate::log::warn("Failed to open the browser", e);
            self.notify(format!("Failed to open {url}"), true, Vec::new());
        }
    }

    /// 打开堆栈帧所在的源文件，有多个同名文件时在 `(x, y)` 下方列出。
    pub(super) fn open_sources(&mut self, name: &str, method: &str, line: u32, (x, y): (i32, i32)) {
        let files = self.project.sources(name, method);
        if let [file] = files.as_slice() {
            self.open_source(file, line);
        } else if !files.is_empty() {
            let items = files.into_iter().map(|file| {
                let label = file.strip_prefix(&self.project.root).unwrap_or(&file).display().to_string();
                Item::new(label, move |app| app.open_source(&file, line))
            });
            let menu = Menu::new(x, y + 1, items.collect());
            self.open(Box::new(menu));
        }
    }

    fn open_source(&mut self, file: &Path, line: u32) {
        if let Err(e) = desktop::open_file(file, line) {
            crate::log::warn(format_args!("Failed to open {}", file.display()), e);
            self.notify(format!("Failed to open {} in Winc", file_name(file)), true, Vec::new());
        }
    }

    pub(super) fn notify(&mut self, text: impl Into<String>, error: bool, links: Vec<(&'static str, Command)>) {
        let time = if links.is_empty() { NOTIFICATION } else { NOTIFICATION * 2 };
        self.notification = Some(Notification { text: text.into(), error, links });
        self.cancel(self.notification_timer);
        self.notification_timer = Some(self.later(time, |app| app.notification = None));
    }

    // ---- 导入与导出 ----

    fn file_folder(&self) -> PathBuf {
        let last = self.state.export_folder.as_ref().map(PathBuf::from);
        last.filter(|folder| folder.is_dir()).unwrap_or_else(|| self.project.root.clone())
    }

    pub(super) fn import_file(&mut self) {
        let chooser =
            FileChooser::open("Select a Logcat File", &self.file_folder(), logcat_files::EXTENSIONS, |app, file| app.open_file(&file));
        self.open(chooser);
    }

    pub(super) fn can_export(&self) -> bool {
        self.selected.as_ref().is_some_and(|device| !device.is_file()) && !self.backlog.is_empty()
    }

    pub(super) fn export_file(&mut self) {
        let Some(device) = self.selected.clone() else { return };
        let time = chrono::Local::now().format("%Y-%m-%d_%H%M%S");
        let name = format!("{}-Android-{}_{time}.logcat", device.name.replace(' ', "-"), device.release).replace(['/', '\\', ':'], "_");
        let suggested = self.file_folder().join(name);
        let chooser = FileChooser::save("Export Logs to a File", &suggested, move |app, mut file| {
            if !file.to_string_lossy().ends_with(".logcat") {
                file.as_mut_os_string().push(".logcat");
            }
            if file.exists() {
                let message = format!("{} already exists. Overwrite?", file_name(&file));
                app.open(dialogs::confirm("Export Logs to a File", &message, move |app| app.export(device, file)));
            } else {
                app.export(device, file);
            }
        });
        self.open(chooser);
    }

    fn export(&mut self, device: Device, file: PathBuf) {
        let messages: Vec<_> = self.backlog.iter().cloned().collect();
        let filter = self.filter_field.text().to_owned();
        let project = self.project.clone();
        self.state.export_folder = file.parent().map(|folder| folder.to_string_lossy().into_owned());
        self.state.save_project();
        self.background(move |poster| match logcat_files::write(&file, &messages, &device, &filter, &project.application_ids()) {
            Ok(()) => poster.post(move |app| {
                let in_editor = file.clone();
                let links: Vec<(&'static str, Command)> = vec![
                    ("Open in Editor", Rc::new(move |app| app.open_source(&in_editor, 0))),
                    ("Open in Logcat", Rc::new(move |app| app.open_file(&file))),
                ];
                app.notify("Log exported successfully", false, links);
            }),
            Err(e) => {
                crate::log::warn(format_args!("Failed to export {}", file.display()), e);
                poster.post(move |app| app.notify(format!("Failed to save {}", file.display()), true, Vec::new()));
            }
        });
    }
}
