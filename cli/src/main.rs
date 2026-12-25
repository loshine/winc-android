//! Winc 的 Android 插件使用的程序，每个功能是一个子命令。
//!
//! 参数为 `子命令 --project 目录 --sdk 目录` 与该功能自己的选项，值为空的选项视为未设置。
//! 结果写到标准输出，由 Winc 显示；失败时原因写到标准错误。

mod adb;
mod capture;
mod context;
mod desktop;
mod device;
mod device_list;
mod device_tracker;
mod emulator;
mod gradle;
mod java;
mod json;
mod log;
mod logcat;
mod process;
mod project;
mod run;
mod sdk;
mod shell;
mod ui;
mod util;

use std::io::Write;
use std::process::ExitCode;

use crate::context::Context;

fn main() -> ExitCode {
    // 界面占用整个终端，出错信息只能写入日志。
    std::panic::set_hook(Box::new(|info| log::warn("Unexpected error", info)));
    #[cfg(windows)]
    process::keep_handles();
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    // 输出的读取方可能已经离开，写不出去时没有别的事可做。
    match run(&command, args) {
        Ok(text) => {
            let _ = std::io::stdout().write_all(text.as_bytes());
            ExitCode::SUCCESS
        }
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "{message}");
            ExitCode::FAILURE
        }
    }
}

/// 执行子命令，返回显示给用户的文字。
fn run(command: &str, args: impl Iterator<Item = String>) -> Result<String, String> {
    let context = Context::new(args);
    match command {
        "logcat" => logcat::run(&context),
        "devices" => device_list::print(&context),
        "sync" => gradle::sync(&context),
        "variants" => gradle::variants(&context),
        "run" => run::run(&context),
        "select-device" => run::select::device(&context),
        "select-variant" => run::select::variant(&context),
        "add-run-configuration" => run::configuration::add(&context),
        "build" => run::build::build(&context),
        "rebuild" => run::build::rebuild(&context),
        "clean" => run::build::clean(&context),
        "stop" => run::control::stop(&context),
        "restart" => run::control::restart(&context),
        "uninstall" => run::control::uninstall(&context),
        "clear-data" => run::control::clear_data(&context),
        "screenshot" => capture::screenshot(&context),
        "recording" => capture::recording(),
        shell::PRINT => shell::print(),
        capture::RECORDER => capture::recorder(&context),
        _ => Err(format!("Unknown command: {command}")),
    }
}

#[cfg(test)]
mod tests {
    use super::run;

    /// Winc 忽略同一栏中多出的按钮，`winc plugin check` 不会指出。多出的输入也被忽略，用到它们的命令随之失效。
    #[test]
    fn stays_within_limits() {
        let plugin = crate::json::parse(include_str!("../../plugins/android/plugin.json")).unwrap();
        let buttons = plugin.get("contributes").get("buttons").items();
        assert!(!buttons.is_empty());
        assert!(plugin.get("contributes").get("inputs").items().len() <= 16);
        for bar in ["toolbar", "statusBar", "tabBar"] {
            assert!(buttons.iter().filter(|button| button.get("where").as_str() == Some(bar)).count() <= 4, "{bar}");
        }
    }

    /// 设备、变体与运行配置由程序保存。让 Winc 也记住的话，命令不再询问，就无法重新选择。
    #[test]
    fn always_asks_for_selection() {
        let plugin = crate::json::parse(include_str!("../../plugins/android/plugin.json")).unwrap();
        let inputs = plugin.get("contributes").get("inputs").items();
        for key in ["runDevice", "runVariant", "launchTarget", "launchFlags", "installFlags"] {
            let input = inputs.iter().find(|input| input.get("key").as_str() == Some(key)).unwrap();
            assert_eq!(input.get("remember").as_bool(), Some(false), "{key}");
        }
    }

    /// 按钮与菜单的条件和命令不同的话，有的项目只能从命令面板使用。
    #[test]
    fn shows_buttons_with_commands() {
        let plugin = crate::json::parse(include_str!("../../plugins/android/plugin.json")).unwrap();
        let contributes = plugin.get("contributes");
        let files = |key: &str| {
            let items = contributes.get(key).items().iter();
            let conditions = items.map(|item| item.get("when").get("projectFiles").strings().collect::<Vec<_>>());
            conditions.filter(|files| !files.is_empty()).collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(files("commands").len(), 1);
        assert!(files("buttons") == files("commands") && files("menus") == files("commands"));
    }

    #[test]
    fn rejects_unknown_commands() {
        assert_eq!(run("--project", std::iter::empty()).unwrap_err(), "Unknown command: --project");
    }
}
