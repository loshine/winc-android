//! 本机的模拟器：列出已创建的虚拟设备（AVD），并启动它们。

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::adb::find_program;
use crate::process::spawn_detached;
use crate::sdk;
use crate::util::{data_folder, env, home, spawn};

/// 虚拟设备。
#[derive(Clone, PartialEq, Debug)]
pub struct Avd {
    /// 只含字母、数字与 `._-`，用来启动它。
    pub name: String,
    /// 系统的 API 级别，未知时为空。
    pub api: String,
}

#[derive(Clone)]
pub struct Emulator {
    program: PathBuf,
    /// 所在的 SDK，在 `PATH` 中找到时未知。
    sdk: Option<PathBuf>,
}

impl Emulator {
    /// 查找的位置与 adb 相同。
    pub fn find(sdk: Option<&str>, project: &Path) -> Option<Self> {
        let in_sdk = sdk::folders(sdk, project)
            .into_iter()
            .find_map(|root| find_program("emulator", [root.join("emulator")]).map(|program| Self { program, sdk: Some(root) }));
        in_sdk.or_else(|| find_program("emulator", sdk::path_folders()).map(|program| Self { program, sdk: None }))
    }

    /// 启动虚拟设备。它不随本进程结束，输出写入数据目录。
    ///
    /// 模拟器退出后以失败的原因调用 `on_exit`，正常退出时为 `None`。
    pub fn start(&self, avd: &str, on_exit: impl FnOnce(Option<String>) + Send + 'static) -> io::Result<()> {
        let folder = data_folder().join("emulator");
        fs::create_dir_all(&folder)?;
        let log = folder.join(format!("{avd}.log"));
        let output = File::create(&log)?;
        let mut command = Command::new(&self.program);
        command.args(["-avd", avd]).stdin(Stdio::null()).stdout(output.try_clone()?).stderr(output);
        // 不占用项目目录，否则 Windows 上不能移动或删除它。
        if let Some(folder) = self.program.parent() {
            command.current_dir(folder);
        }
        // 环境变量可能指向另一个 SDK，那里不一定有所需的系统镜像。
        if let Some(sdk) = &self.sdk {
            command.env("ANDROID_HOME", sdk).env("ANDROID_SDK_ROOT", sdk);
        }
        let mut child = spawn_detached(&mut command)?;
        spawn("emulator", move || {
            let reason = match child.wait() {
                Ok(status) if status.success() => None,
                Ok(status) => {
                    let text = fs::read(&log).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
                    Some(failure(&text).unwrap_or_else(|| format!("the emulator exited with {status}")))
                }
                Err(e) => Some(e.to_string()),
            };
            on_exit(reason);
        });
        Ok(())
    }
}

/// 输出中最能说明失败原因的一行：最后一条错误，没有时为最后一行，不包括普通日志。
fn failure(output: &str) -> Option<String> {
    let lines = || output.lines().map(str::trim).filter(|line| !line.is_empty());
    let error = lines().filter_map(|line| ["FATAL", "ERROR", "PANIC"].iter().find_map(|level| line.strip_prefix(level))).next_back();
    let is_log = |line: &&str| ["INFO", "WARNING", "DEBUG", "VERBOSE"].iter().any(|level| line.starts_with(level));
    let reason = error.or_else(|| lines().next_back().filter(|line| !is_log(line)))?.trim_start_matches([' ', '|', ':']);
    Some(reason.to_owned())
}

/// 本机所有的虚拟设备，按名称排列。
pub fn avds() -> Vec<Avd> {
    avds_in(&avd_folder())
}

/// 与模拟器查找的目录一致。
fn avd_folder() -> PathBuf {
    let base = env("ANDROID_USER_HOME").or_else(|| env("ANDROID_EMULATOR_HOME")).map(PathBuf::from);
    let base = base.or_else(|| env("ANDROID_SDK_HOME").map(|folder| Path::new(&folder).join(".android")));
    env("ANDROID_AVD_HOME").map_or_else(|| base.unwrap_or_else(|| home().join(".android")).join("avd"), PathBuf::from)
}

/// 每个虚拟设备有一个 `名称.ini`，指向存放它的目录。
fn avds_in(folder: &Path) -> Vec<Avd> {
    let mut avds: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.path();
            let name = file.file_name()?.to_str()?.strip_suffix(".ini")?.to_owned();
            let ini = fs::read_to_string(&file).ok()?;
            // 复制或移动过的虚拟设备，绝对路径可能已经失效。
            let paths = [value(&ini, "path").map(PathBuf::from), Some(folder.join(format!("{name}.avd")))];
            let config = paths.into_iter().flatten().find_map(|path| fs::read_to_string(path.join("config.ini")).ok())?;
            let target = value(&ini, "target").or_else(|| value(&config, "target")).unwrap_or_default();
            Some(Avd { name, api: api(target) })
        })
        .collect();
    avds.sort_by_cached_key(|avd| avd.name.to_lowercase());
    avds
}

/// `target` 形如 `android-36`、`android-36.1`、`android-34-ext12`，预览版为代号。
fn api(target: &str) -> String {
    target.strip_prefix("android-").and_then(|api| api.split('-').next()).unwrap_or_default().to_owned()
}

/// 模拟器写入的配置在等号两侧可能有空格。
fn value<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    ini.lines().filter_map(|line| line.split_once('=')).find(|(name, _)| name.trim() == key).map(|(_, value)| value.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_avds() {
        let folder = std::env::temp_dir().join(format!("winc-avds-{}", std::process::id()));
        let elsewhere = folder.join("elsewhere");
        for path in [folder.join("b.avd"), elsewhere.clone()] {
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("config.ini"), "hw.lcd.density = 420\ntarget = android-34-ext12\n").unwrap();
        }
        fs::write(folder.join("b.ini"), "path=/moved/away/b.avd\ntarget=android-36.1\n").unwrap();
        fs::write(folder.join("A.ini"), format!("path={}\r\n", elsewhere.display())).unwrap();
        // 目录已被删除，不能启动。
        fs::write(folder.join("gone.ini"), "path=/gone.avd\ntarget=android-30\n").unwrap();
        let avds = avds_in(&folder);
        fs::remove_dir_all(&folder).unwrap();
        let expected = [("A", "34"), ("b", "36.1")].map(|(name, api)| Avd { name: name.to_owned(), api: api.to_owned() });
        assert_eq!(avds, expected);
        assert_eq!(avds_in(&folder), []);
    }

    #[test]
    fn explains_failures() {
        let output = "INFO    | Android emulator version 37\nERROR   | Running multiple emulators is not supported.\nINFO    | bye\n";
        assert_eq!(failure(output).as_deref(), Some("Running multiple emulators is not supported."));
        assert_eq!(failure("PANIC: Missing emulator engine\n").as_deref(), Some("Missing emulator engine"));
        assert_eq!(failure("something\n\n").as_deref(), Some("something"));
        // 被系统结束时只有普通日志。
        assert_eq!(failure("INFO         | GPU Version\n"), None);
        assert_eq!(failure(""), None);
    }
}
