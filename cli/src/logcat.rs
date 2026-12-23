//! 终端中的 Logcat，外观与行为同 Android Studio。

mod app;
mod completion;
mod dialogs;
mod document;
mod embedded;
mod filter;
mod filter_lexer;
mod filter_parser;
mod folding;
mod format;
mod links;
mod log_painter;
mod log_view;
mod logcat_files;
mod logcat_reader;
mod message;
mod pattern;
mod popups;
mod process_monitor;
mod session;
mod stack_traces;
mod state;
mod time;
mod zip;

use crate::context::Context;
use crate::project::Project;
use crate::util::data_folder;
use state::State;

/// 打开 Logcat，直到用户退出。选项 `--application-id` 是用户填写的包名。
pub fn run(context: Context) -> Result<String, String> {
    let project = Project::new(context.root.clone(), context.sdk(), context.option("--application-id"));
    project.refresh();
    let folder = data_folder();
    let state = State::new(&folder, &context.root);
    app::run(context.adb, context.emulator, project, state, folder).map(|()| String::new()).map_err(|e| e.to_string())
}
