//! 在设备上安装应用。

use std::io::{IsTerminal, Write};
use std::time::Duration;

use crate::adb::Adb;
use crate::util::{file_name, regex};

use super::apk::Apk;
use super::say;
use super::target::{NOUGAT, ReadyDevice};

/// 通过无线网络安装较大的应用可能需要几分钟。
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
/// 从这个版本起应用在运行时申请权限。
const MARSHMALLOW: i32 = 23;

/// 安装应用，保留已有的数据。需要先卸载已安装的应用时返回原因，见 [`replace`]。`flags` 是追加给 `adb install` 的参数，以空格分隔。
pub fn install(adb: &Adb, device: &ReadyDevice, apk: &Apk, flags: &str) -> Result<Option<String>, String> {
    say(&format!("Installing {} on {}", file_name(&apk.file), device.name));
    let Err(output) = adb_install(adb, device, apk, flags) else { return Ok(None) };
    let failure = Failure::of(&output);
    if failure.needs_uninstall() { Ok(Some(failure.explain())) } else { Err(format!("The app was not installed. {}", failure.explain())) }
}

/// 询问用户，同意后卸载已安装的应用，连同它的数据，再重新安装。只要还有用户安装着原来的应用，就不能安装，因此为所有用户卸载。`reason` 由 [`install`] 返回。
pub fn replace(adb: &Adb, device: &ReadyDevice, apk: &Apk, flags: &str, reason: &str) -> Result<(), String> {
    let id = &apk.application_id;
    if !confirm(&format!("{reason}\nUninstall {id} from {} for all users and delete its data?", device.name)) {
        return Err(String::from("The app was not installed."));
    }
    device.uninstall(adb, id, true).map_err(|e| format!("{id} was not uninstalled - {e}"))?;
    adb_install(adb, device, apk, flags).map_err(|output| format!("The app was not installed. {}", Failure::of(&output).explain()))
}

/// 失败时返回 adb 的输出。
fn adb_install(adb: &Adb, device: &ReadyDevice, apk: &Apk, flags: &str) -> Result<(), String> {
    let file = apk.file.to_string_lossy();
    // 允许只供测试的应用，它们不能通过其他方式安装。
    let mut args = vec!["-s", &device.serial, "install", "-r", "-t"];
    let user = device.user.map(|user| user.to_string());
    if let Some(user) = user.as_ref().filter(|_| !flags.split_whitespace().any(|flag| flag == "--user")) {
        args.extend(["--user", user]);
    }
    // 更旧的系统在安装时就授予全部权限，没有这个参数。
    args.extend(flags.split_whitespace().filter(|flag| *flag != "-g" || device.sdk >= MARSHMALLOW));
    args.push(&file);
    let output = adb.run(INSTALL_TIMEOUT, &args).map_err(|e| e.to_string())?;
    if is_installed(&output, device.sdk) { Ok(()) } else { Err(output) }
}

/// 由 `adb install` 的输出判断是否成功。旧版本的 adb 失败时退出码也为 0。
/// Android 7.0 之前的系统从不返回退出码，因此还要求明确写出成功；较新的系统增量安装时不一定写出。
fn is_installed(output: &str, sdk: i32) -> bool {
    !output.contains("Failure [") && (sdk >= NOUGAT || output.lines().any(|line| line.trim() == "Success"))
}

/// 用户在安装参数中指定的用户，没有指定，或不是一个具体的用户时为空。
pub fn user(flags: &str) -> Option<u32> {
    let mut flags = flags.split_whitespace();
    flags.find(|flag| *flag == "--user")?;
    flags.next()?.parse().ok()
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
            // 参数有误时，系统输出异常与调用栈。
            "" => {
                let exception = regex!(r"(?m)^\s*(?:(?:java|android)\.[\w.$]+|Error): (.+?)\s*$").captures(self.message);
                return exception.map_or(self.message, |found| found.get(1).map_or("", |group| group.as_str())).to_owned();
            }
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
        let output = "adb: failed to install a.apk: \nException occurred while executing:\njava.lang.IllegalArgumentException: Unknown option --x\r\n\tat a.b(C.java:1)\n";
        assert_eq!(Failure::of(output).explain(), "Unknown option --x");
        assert_eq!(Failure::of("adb: device offline\n").explain(), "adb: device offline");
        assert_eq!(Failure::of("\tpkg: /data/local/tmp/a.apk\nError: Unknown option: --x\n").explain(), "Unknown option: --x");
    }

    #[test]
    fn recognizes_success() {
        let old = "[100%] /data/local/tmp/a.apk\n\tpkg: /data/local/tmp/a.apk\n";
        assert!(is_installed(&format!("{old}Success\r\n"), 22));
        // 失败时没有写明，或者设备中途断开。
        assert!(!is_installed(&format!("{old}Error: Unknown option: -x\n"), 22) && !is_installed(old, 22));
        assert!(!is_installed("Failure [X]", 22) && !is_installed("Failure [X]", 36));
        assert!(is_installed("Performing Incremental Install\nInstall command complete in 5 ms\n", 36));
    }

    #[test]
    fn reads_user() {
        assert_eq!(["-g --user 10", "-g", "--user current", "--user"].map(user), [Some(10), None, None, None]);
    }
}
