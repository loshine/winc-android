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
mod opened;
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

/// 刚刚运行的应用。
#[derive(Clone)]
pub struct Launched {
    pub application_id: String,
    /// 见 [`crate::device::Device::id`]。
    pub device: String,
    /// 安装到的用户，系统不区分用户时为空。
    pub user: Option<u32>,
}

/// 打开 Logcat，直到用户退出。选项 `--application-id` 是用户填写的包名。
pub fn run(context: &Context) -> Result<String, String> {
    open(context, None).map(|()| String::new())
}

/// 是否已有 Logcat 正在查看这个应用与它所在的设备，它会继续显示重新启动的应用。
pub fn is_opened(context: &Context, app: &Launched) -> bool {
    opened::is_opened(&data_folder(), &context.root, &app.device, &app.application_id)
}

/// 打开 Logcat，直到用户退出。运行应用之后打开时，选中它所在的设备并只看项目的应用。
pub fn open(context: &Context, launched: Option<Launched>) -> Result<(), String> {
    let folder = data_folder();
    let mut state = State::new(&folder, &context.root);
    let mut project = Project::new(context.root.clone(), context.sdk(), context.option("--application-id"));
    if let Some(launched) = launched {
        project.include(launched.application_id);
        state.device = Some(launched.device);
        // 用户在此基础上增加的条件仍然有用。
        if !state.filter.as_ref().is_some_and(|filter| filter.contains(MINE) && !filter.contains("-package:mine")) {
            state.temporary_filter = Some(format!("{MINE} "));
        }
    }
    project.refresh();
    app::run(context.adb.clone(), context.emulator.clone(), project, state, folder).map_err(|e| e.to_string())
}

/// 过滤当前项目的应用。
const MINE: &str = "package:mine";
