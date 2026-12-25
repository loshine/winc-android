//! 控制最近一次运行的应用：停止、重新启动、卸载与清除数据。
//!
//! 只针对从 Winc 运行过的应用与它所在的设备，不推测，以免误删其他应用的数据。
//! 同样只针对安装到的用户，工作资料等其他用户中的同一个应用不受影响。

use crate::adb::{self, Adb};
use crate::context::Context;
use crate::gradle;
use crate::logcat::Launched;
use crate::util::in_parallel;

use super::launch::Launch;
use super::saved::Saved;
use super::target::{self, ReadyDevice};

/// 子命令 `stop`。
pub fn stop(context: &Context) -> Result<String, String> {
    each(context, |app| {
        app.force_stop()?;
        Ok(format!("Stopped {app}"))
    })
}

/// 子命令 `restart`，不重新构建与安装，启动主界面。
pub fn restart(context: &Context) -> Result<String, String> {
    each(context, |app| {
        app.force_stop()?;
        match Launch::default().start(app.adb, &app.device, &app.id, "")? {
            Some(_) => Ok(format!("Restarted {app}")),
            None => Err(format!("{} has no launcher activity to start.", app.id)),
        }
    })
}

/// 子命令 `uninstall`，连同数据一起删除。由 Winc 事先请用户确认。
pub fn uninstall(context: &Context) -> Result<String, String> {
    each(context, |app| {
        app.device.uninstall(app.adb, &app.id, false).map_err(|e| format!("{app} was not uninstalled - {e}"))?;
        Ok(format!("Uninstalled {app}"))
    })
}

/// 子命令 `clear-data`，权限也恢复为未授予。由 Winc 事先请用户确认。
pub fn clear_data(context: &Context) -> Result<String, String> {
    each(context, |app| {
        let output = app.shell(&format!("pm clear{} {}", app.device.shell_user(), app.id))?;
        if output.contains("Success") {
            Ok(format!("Cleared the data of {app}"))
        } else {
            Err(format!("The data of {app} was not cleared. {}", output.trim()))
        }
    })
}

/// 对最近一次运行到的每台设备同时执行，每台的结果占一行。有设备失败时，整体也算失败。
fn each(context: &Context, action: impl Fn(&App) -> Result<String, String> + Sync) -> Result<String, String> {
    let adb = context.adb()?;
    let last = Saved::load(&gradle::find(context)?).last;
    if last.is_empty() {
        return Err(String::from("No app has been run from Winc in this project. Run it first."));
    }
    summarize(in_parallel(last, |app| App::find(adb, app).and_then(|app| action(&app))))
}

/// 失败的排在前面。
fn summarize(results: Vec<Result<String, String>>) -> Result<String, String> {
    let (done, failed): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
    let any_failed = !failed.is_empty();
    let lines: Vec<String> = failed.into_iter().chain(done).map(|result| result.unwrap_or_else(|e| e)).collect();
    if any_failed { Err(lines.join("\n")) } else { Ok(lines.join("\n")) }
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
    fn find(adb: &'a Adb, app: Launched) -> Result<Self, String> {
        let app = Self { adb, device: target::connected(adb, &app.device, app.user)?, id: app.application_id };
        // 没有安装时，较新的系统以失败的退出码结束，较旧的没有输出。
        match app.device.shell(adb, &format!("pm path{} {}", app.device.shell_user(), app.id)) {
            Ok(text) if text.contains("package:") => Ok(app),
            Err(adb::Error::Failed(text)) => Err(format!("{app} is not available - {text}")),
            Ok(_) | Err(adb::Error::Exited(_)) => Err(format!("{} is not installed on {}.", app.id, app.device.name)),
            Err(e) => Err(format!("{} is not available - {e}", app.device.name)),
        }
    }

    fn force_stop(&self) -> Result<(), String> {
        self.shell(&format!("am force-stop{} {}", self.device.shell_user(), self.id)).map(drop)
    }

    fn shell(&self, command: &str) -> Result<String, String> {
        self.device.shell(self.adb, command).map_err(|e| format!("{} - {e}", self.device.name))
    }
}

#[cfg(test)]
mod tests {
    use super::summarize;

    #[test]
    fn reports_every_device() {
        let ok = |text: &str| Ok(text.to_owned());
        assert_eq!(summarize(vec![ok("a"), ok("b")]).unwrap(), "a\nb");
        assert_eq!(summarize(vec![ok("a"), Err(String::from("b"))]).unwrap_err(), "b\na");
    }
}
