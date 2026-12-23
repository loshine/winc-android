//! 在设备上安装与启动应用。

use std::io::{IsTerminal, Write};
use std::time::Duration;

use crate::adb::Adb;
use crate::util::{file_name, regex};

use super::apk::Apk;
use super::say;
use super::target::ReadyDevice;

const TIMEOUT: Duration = Duration::from_secs(30);
/// 通过无线网络安装较大的应用可能需要几分钟。
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
/// 从这个版本起可以只为当前用户安装，并能查询可以启动的界面。
const NOUGAT: i32 = 24;

/// 安装应用，保留已有的数据。需要先卸载时询问用户。
pub fn install(adb: &Adb, device: &ReadyDevice, apk: &Apk) -> Result<(), String> {
    say(&format!("Installing {} on {}", file_name(&apk.file), device.name));
    let file = apk.file.to_string_lossy();
    // 允许只供测试的应用，它们不能通过其他方式安装。
    let mut args = vec!["-s", &device.serial, "install", "-r", "-t"];
    if device.sdk >= NOUGAT {
        args.extend(["--user", "current"]);
    }
    args.push(&file);
    let install = || adb.run(INSTALL_TIMEOUT, &args).map_err(|e| e.to_string());
    // 旧版本的 adb 失败时退出码也为 0。
    let result = install().and_then(|output| if output.contains("Failure [") { Err(output) } else { Ok(()) });
    let Err(output) = result else { return Ok(()) };
    let failure = Failure::of(&output);
    if !failure.needs_uninstall() {
        return Err(format!("The app was not installed. {}", failure.explain()));
    }
    let id = &apk.application_id;
    if !confirm(&format!("{}\nUninstall {id} from {} and delete its data?", failure.explain(), device.name)) {
        return Err(String::from("The app was not installed."));
    }
    adb.run(TIMEOUT, &["-s", &device.serial, "uninstall", id]).map_err(|e| format!("{id} was not uninstalled - {e}"))?;
    install().map(drop).map_err(|output| format!("The app was not installed. {}", Failure::of(&output).explain()))
}

/// 启动应用的主界面，返回是否已启动。没有主界面时只说明，不算失败。
pub fn launch(adb: &Adb, device: &ReadyDevice, id: &str) -> Result<bool, String> {
    let shell = |command: &str| {
        let output = adb.run(TIMEOUT, &["-s", &device.serial, "shell", command]);
        output.map_err(|e| format!("The app was installed but not started - {e}"))
    };
    if device.sdk < NOUGAT {
        // 这些版本不能查询界面，由 monkey 查找并启动。
        return match shell(&format!("monkey -p {id} -c android.intent.category.LAUNCHER 1")) {
            Ok(_) => {
                say(&format!("Started {id}"));
                Ok(true)
            }
            Err(e) if e.contains("No activities found") => {
                say(NO_ACTIVITY);
                Ok(false)
            }
            Err(e) => Err(e),
        };
    }
    for category in ["LAUNCHER", "LEANBACK_LAUNCHER"] {
        let intent = format!("-a android.intent.action.MAIN -c android.intent.category.{category}");
        let list = shell(&format!("cmd package query-activities --user current --brief {intent} -p {id}"))?;
        let Some(activity) = first_activity(&list, id) else { continue };
        // 内部类的名称含有 $。
        let output = shell(&format!("am start {intent} -n '{activity}'"))?;
        if let Some(line) = output.lines().find(|line| line.starts_with("Error")) {
            return Err(format!("The app was installed but not started - {line}"));
        }
        say(&format!("Started {activity}"));
        return Ok(true);
    }
    say(NO_ACTIVITY);
    Ok(false)
}

const NO_ACTIVITY: &str = "The app was installed. It has no launcher activity to start.";

/// 每个界面占一行，形如 `包名/.类名`，其余行是说明。
fn first_activity<'a>(list: &'a str, id: &str) -> Option<&'a str> {
    list.lines().map(str::trim).find(|line| line.strip_prefix(id).is_some_and(|rest| rest.starts_with('/')))
}

/// 安装失败的原因。
#[derive(PartialEq, Debug)]
struct Failure<'a> {
    /// 系统定义的名称，如 `INSTALL_FAILED_OLDER_SDK`，不是由系统报告时为空。
    code: &'a str,
    message: &'a str,
}

impl<'a> Failure<'a> {
    fn of(output: &'a str) -> Self {
        let Some(found) = regex!(r"Failure \[(\w+)(?:: ([^\n]*?))?\]?\s*(?:\n|$)").captures(output) else {
            return Self { code: "", message: output.trim() };
        };
        let group = |index| found.get(index).map_or("", |group| group.as_str());
        Self { code: group(1), message: group(2) }
    }

    /// 与已安装的版本冲突，只有先卸载才能安装。
    fn needs_uninstall(&self) -> bool {
        matches!(
            self.code,
            "INSTALL_FAILED_UPDATE_INCOMPATIBLE"
                | "INSTALL_FAILED_VERSION_DOWNGRADE"
                | "INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES"
                | "INSTALL_FAILED_PERMISSION_MODEL_DOWNGRADE"
        )
    }

    fn explain(&self) -> String {
        let text = match self.code {
            "INSTALL_FAILED_UPDATE_INCOMPATIBLE" | "INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES" => {
                "The installed app has a different signature."
            }
            "INSTALL_FAILED_VERSION_DOWNGRADE" => "The device has a newer version of the app.",
            "INSTALL_PARSE_FAILED_NO_CERTIFICATES" => "The APK is not signed. Specify a signing configuration for this variant.",
            "INSTALL_FAILED_OLDER_SDK" => "The Android version of the device is lower than the minSdk of the app.",
            "INSTALL_FAILED_INSUFFICIENT_STORAGE" => "The device does not have enough storage.",
            "" => return self.message.to_owned(),
            code if self.message.is_empty() => return code.to_owned(),
            code => return format!("{code}: {}", self.message),
        };
        text.to_owned()
    }
}

/// 在终端中询问，只有明确同意才返回 `true`。
fn confirm(question: &str) -> bool {
    if !std::io::stdin().is_terminal() {
        say(question);
        return false;
    }
    let mut out = std::io::stdout();
    let _ = write!(out, "\n{question} [y/N] ").and_then(|()| out.flush());
    let mut answer = String::new();
    // 读取失败与没有回答相同。
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_failures() {
        let failure = Failure::of(
            "Performing Streamed Install\nadb: failed to install a.apk: Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package com.a signatures do not match newer version; ignoring!]\n",
        );
        assert!(failure.needs_uninstall());
        let failure = Failure::of("Failure [INSTALL_FAILED_OLDER_SDK]");
        assert_eq!((failure.code, failure.message, failure.needs_uninstall()), ("INSTALL_FAILED_OLDER_SDK", "", false));
        assert_eq!(Failure::of("Failure [X: a [b] c]\r\n").explain(), "X: a [b] c");
        assert_eq!(Failure::of("adb: device offline\n").explain(), "adb: device offline");
    }

    #[test]
    fn finds_activities() {
        let list = "1 activities found:\n  Activity #0:\n    priority=0 match=0x108000\n    com.a/.Main$Inner\n";
        assert_eq!(first_activity(list, "com.a"), Some("com.a/.Main$Inner"));
        assert_eq!(first_activity("No activities found", "com.a"), None);
        assert_eq!(first_activity("com.ab/.Main", "com.a"), None);
    }
}
