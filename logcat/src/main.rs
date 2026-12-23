//! 终端中的 Logcat，外观与行为同 Android Studio。
//!
//! 参数为 `--project 目录 --sdk 目录 --application-id 包名`，值为空的参数视为未设置。
//! 加上 `--run devices|screenshot|recording` 时不显示 Logcat，见 [`capture`]。

mod adb;
mod app;
mod capture;
mod completion;
mod console;
mod desktop;
mod device;
mod device_tracker;
mod dialog;
mod dialogs;
mod document;
mod embedded;
mod file_chooser;
mod filter;
mod filter_lexer;
mod filter_parser;
mod folding;
mod format;
mod icon;
mod images;
mod json;
mod links;
mod log;
mod log_painter;
mod log_view;
mod logcat_files;
mod logcat_reader;
mod menu;
mod message;
mod pattern;
mod picture;
mod popup;
mod process_monitor;
mod project;
mod recorder;
mod recording;
mod save;
mod screen;
mod session;
mod stack_traces;
mod state;
mod terminal;
mod text_field;
mod theme;
mod time;
mod util;
mod width;
mod zip;

use std::collections::HashMap;
use std::fmt::Display;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use crate::adb::Adb;
use crate::capture::Capture;
use crate::project::Project;
use crate::state::State;

fn main() -> ExitCode {
    // 界面占用整个终端，出错信息只能写入日志。
    std::panic::set_hook(Box::new(|info| log::warn("Unexpected error", info)));
    let mut options = options(std::env::args().skip(1));
    let root = util::absolute(Path::new(&options.remove("--project").unwrap_or_default()));
    let sdk = options.remove("--sdk").filter(|sdk| !sdk.trim().is_empty());
    let adb = Adb::find(sdk.as_deref(), &root);
    if let Some(action) = options.remove("--run") {
        return finish(Capture { adb, project: &root, options: &options }.run(&action));
    }
    let project = Project::new(root.clone(), &options.remove("--application-id").unwrap_or_default());
    project.refresh();
    let folder = state::default_folder();
    let state = State::new(&folder, &root);
    finish(app::run(adb, project, state, folder).map(|()| String::new()))
}

/// 读取方可能已经离开，写不出去时没有别的事可做。
fn finish(result: Result<String, impl Display>) -> ExitCode {
    match result {
        Ok(text) => {
            let _ = std::io::stdout().write_all(text.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "{e}");
            ExitCode::FAILURE
        }
    }
}

/// 值为空时可能整个缺失，后面紧跟着下一个选项。
fn options(args: impl Iterator<Item = String>) -> HashMap<String, String> {
    let mut options = HashMap::new();
    let mut args = args.peekable();
    while let Some(name) = args.next() {
        if name.starts_with("--")
            && let Some(value) = args.next_if(|next| !next.starts_with("--"))
        {
            options.insert(name, value);
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::options;

    #[test]
    fn skips_options_without_value() {
        let args = ["--project", "/p", "--sdk", "--application-id", "com.a"].map(str::to_owned);
        let options = options(args.into_iter());
        assert_eq!(options.len(), 2);
        assert_eq!(options["--application-id"], "com.a");
    }
}
