//! 控制最近一次运行的应用：停止、重新启动、卸载与清除数据。
//!
//! 只针对从 Winc 运行过的应用与它所在的设备，不推测，以免误删其他应用的数据。

use std::time::Duration;

use crate::adb::Adb;
use crate::context::Context;
use crate::gradle;

use super::launch::Launch;
use super::saved::Saved;
use super::target::{self, ReadyDevice};

const TIMEOUT: Duration = Duration::from_secs(30);

/// 子命令 `stop`。
pub fn stop(context: &Context) -> Result<String, String> {
    let app = App::last(context)?;
    app.force_stop()?;
    Ok(format!("Stopped {app}"))
}

/// 子命令 `restart`，不重新构建与安装，启动主界面。
pub fn restart(context: &Context) -> Result<String, String> {
    let app = App::last(context)?;
    app.force_stop()?;
    match Launch::default().start(app.adb, &app.device, &app.id, "")? {
        Some(_) => Ok(format!("Restarted {app}")),
        None => Err(format!("{} has no launcher activity to start.", app.id)),
    }
}

/// 子命令 `uninstall`，连同数据一起删除。由 Winc 事先请用户确认。
pub fn uninstall(context: &Context) -> Result<String, String> {
    let app = App::last(context)?;
    let failed = |e| format!("{app} was not uninstalled - {e}");
    let output = app.adb.run(TIMEOUT, &["-s", &app.device.serial, "uninstall", &app.id]).map_err(|e| failed(e.to_string()))?;
    // 旧版本的 adb 失败时退出码也为 0。
    if output.contains("Success") { Ok(format!("Uninstalled {app}")) } else { Err(failed(output.trim().to_owned())) }
}

/// 子命令 `clear-data`，权限也恢复为未授予。由 Winc 事先请用户确认。
pub fn clear_data(context: &Context) -> Result<String, String> {
    let app = App::last(context)?;
    let output = app.shell(&format!("pm clear {}", app.id))?;
    if output.contains("Success") {
        Ok(format!("Cleared the data of {app}"))
    } else {
        Err(format!("The data of {app} was not cleared. {}", output.trim()))
    }
}

/// 最近一次运行的应用，仍安装在已连接的设备上。
struct App<'a> {
    adb: &'a Adb,
    device: ReadyDevice,
    id: String,
}

impl std::fmt::Display for App<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} on {}", self.id, self.device.name)
    }
}

impl<'a> App<'a> {
    fn last(context: &'a Context) -> Result<Self, String> {
        let adb = context.adb()?;
        let last = Saved::load(&gradle::find(context)?).last.ok_or("No app has been run from Winc in this project. Run it first.")?;
        let app = Self { adb, device: target::connected(adb, &last.device)?, id: last.application_id };
        // 没有安装时，较新的系统以失败的退出码结束，较旧的没有输出。
        let path = adb.run(TIMEOUT, &["-s", &app.device.serial, "shell", &format!("pm path {}", app.id)]);
        match path {
            Err(crate::adb::Error::Failed(text)) if !text.starts_with("adb exited") => Err(format!("{app} is not available - {text}")),
            Ok(text) if text.contains("package:") => Ok(app),
            Ok(_) | Err(crate::adb::Error::Failed(_)) => Err(format!("{} is not installed on {}.", app.id, app.device.name)),
            Err(e) => Err(format!("{} is not available - {e}", app.device.name)),
        }
    }

    fn force_stop(&self) -> Result<(), String> {
        self.shell(&format!("am force-stop {}", self.id)).map(drop)
    }

    fn shell(&self, command: &str) -> Result<String, String> {
        self.adb.run(TIMEOUT, &["-s", &self.device.serial, "shell", command]).map_err(|e| format!("{} - {e}", self.device.name))
    }
}
