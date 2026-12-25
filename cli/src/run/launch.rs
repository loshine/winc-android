//! 在设备上启动应用：主界面、指定的界面或链接。

use crate::adb::Adb;
use crate::context::Context;
use crate::util::{quote, regex};

use super::say;
use super::target::{NOUGAT, ReadyDevice};

/// 主界面的类别，后一个用于电视。
const CATEGORIES: [&str; 2] = ["LAUNCHER", "LEANBACK_LAUNCHER"];

/// 启动的内容与附加的参数，默认为应用的主界面。
#[derive(Default)]
pub struct Launch<'a> {
    /// 界面的类名或链接，为空时是主界面。
    pub target: &'a str,
    /// 追加给 `am start` 的参数，由设备的 shell 解析，可以使用引号。
    pub flags: &'a str,
}

impl<'a> Launch<'a> {
    /// 读取选项 `--launch` 与 `--launch-flags`。
    pub fn of(context: &'a Context) -> Self {
        Self { target: context.option("--launch"), flags: context.option("--launch-flags") }
    }

    /// 启动，返回启动的界面、链接或包名。没有主界面时返回 `None`。`namespace` 用来补全省略了包名的类名。
    pub fn start(&self, adb: &Adb, device: &ReadyDevice, id: &str, namespace: &str) -> Result<Option<String>, String> {
        let shell = |command: &str| device.shell(adb, command).map_err(|e| e.to_string());
        let user = device.shell_user();
        let start = |intent: &str, started: &str| {
            let output = shell(&format!("am start{user} {intent} {}", self.flags)).map_err(|e| explain(&e).unwrap_or(e))?;
            explain(&output).map_or_else(|| Ok(Some(started.to_owned())), Err)
        };
        if is_link(self.target) {
            // 只由这个应用打开。较旧的系统不支持指定，可能让用户选择应用。
            let package = if device.sdk < NOUGAT { String::new() } else { format!(" -p {id}") };
            // 链接可能含有 &，下面的内部类名称含有 $。
            let link = quote(self.target);
            return start(&format!("-a android.intent.action.VIEW -c android.intent.category.BROWSABLE -d {link}{package}"), self.target);
        }
        if !self.target.is_empty() {
            let activity = component(self.target, id, namespace);
            return start(&format!("-n {}", quote(&activity)), &activity);
        }
        if device.sdk < NOUGAT {
            if !self.flags.is_empty() {
                say("The launch flags are ignored. On this Android version they need an activity or a link.");
            }
            // 这些版本不能查询界面，由 monkey 查找并启动。
            for category in CATEGORIES {
                // 找不到界面时，这些系统的退出码也为 0。
                match shell(&format!("monkey -p {id} -c android.intent.category.{category} 1")) {
                    Ok(output) | Err(output) if output.contains("No activities found") => {}
                    Ok(_) => return Ok(Some(id.to_owned())),
                    Err(e) => return Err(e),
                }
            }
            return Ok(None);
        }
        for category in CATEGORIES {
            let intent = format!("-a android.intent.action.MAIN -c android.intent.category.{category}");
            let list = shell(&format!("cmd package query-activities{user} --brief {intent} -p {id}"))?;
            if let Some(activity) = first_activity(&list, id) {
                return start(&format!("{intent} -n {}", quote(activity)), activity);
            }
        }
        Ok(None)
    }
}

/// 以协议开头，如 `https://…` 与 `app:page`。类名中没有冒号。
pub fn is_link(target: &str) -> bool {
    regex!(r"^[A-Za-z][A-Za-z0-9+.-]*:").is_match(target)
}

/// 界面在系统中的名称，形如 `包名/类名`。类名的写法与 Manifest 相同，可以省略 namespace。
fn component(activity: &str, id: &str, namespace: &str) -> String {
    match activity {
        name if name.contains('/') => name.to_owned(),
        name if name.starts_with('.') => format!("{id}/{namespace}{name}"),
        name if name.contains('.') => format!("{id}/{name}"),
        name => format!("{id}/{namespace}.{name}"),
    }
}

/// 每个界面占一行，形如 `包名/.类名`，其余行是说明。
fn first_activity<'a>(list: &'a str, id: &str) -> Option<&'a str> {
    list.lines().map(str::trim).find(|line| line.strip_prefix(id).is_some_and(|rest| rest.starts_with('/')))
}

/// `am` 报告的失败原因，成功时为 `None`。失败时退出码也可能为 0。
fn explain(output: &str) -> Option<String> {
    if output.contains("Permission Denial") && output.contains("not exported") {
        return Some(String::from(
            "The activity is not exported, so only the app itself can start it. Set android:exported=\"true\" for it.",
        ));
    }
    let find = |start: &str| output.lines().map(str::trim).find(|line| line.starts_with(start)).map(str::to_owned);
    // 前面可能还有只含编号的 `Error type 3`。
    find("Error: ").or_else(|| find("Error")).or_else(|| find("java.lang."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_activities() {
        let list = "1 activities found:\n  Activity #0:\n    priority=0 match=0x108000\n    com.a/.Main$Inner\n";
        assert_eq!(first_activity(list, "com.a"), Some("com.a/.Main$Inner"));
        assert_eq!(first_activity("No activities found", "com.a"), None);
        assert_eq!(first_activity("com.ab/.Main", "com.a"), None);
    }

    #[test]
    fn names_activities() {
        let name = |activity| component(activity, "com.a.debug", "com.a");
        assert_eq!(name(".ui.Main$Inner"), "com.a.debug/com.a.ui.Main$Inner");
        assert_eq!(name("Main"), "com.a.debug/com.a.Main");
        assert_eq!(name("org.b.Main"), "com.a.debug/org.b.Main");
        assert_eq!(name("com.b/.Main"), "com.b/.Main");
        assert_eq!(quote("a$b'c"), r"'a$b'\''c'");
    }

    #[test]
    fn recognizes_links() {
        assert!(is_link("https://a.com/b?c=1&d") && is_link("my-app:page"));
        assert!(!is_link("") && !is_link(".Main") && !is_link("com.a/.Main") && !is_link("com.a.Main$B"));
    }

    #[test]
    fn explains_failures() {
        let output = "Starting: Intent { }\nError type 3\nError: Activity class {a/b} does not exist.\n";
        assert_eq!(explain(output).as_deref(), Some("Error: Activity class {a/b} does not exist."));
        let output = "\nException occurred while executing 'start':\njava.lang.SecurityException: Permission Denial: starting Intent { } from null (pid=1, uid=2000) not exported from uid 10190\n\tat a.b(C.java:1)";
        assert!(explain(output).unwrap().contains("android:exported"));
        assert_eq!(explain("Starting: Intent { }\nWarning: Activity not started, intent has been delivered\n"), None);
    }
}
