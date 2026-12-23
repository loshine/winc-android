//! 录制设备屏幕，步骤同 Android Studio：在设备上录制，结束后取回文件。模拟器也可以用自带的录屏功能。

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::adb::Adb;
use crate::capture::save::unused;
use crate::util::{now_millis, regex};

const TIMEOUT: Duration = Duration::from_secs(5);
/// 取回半小时的录像可能需要几分钟。
const PULL_TIMEOUT: Duration = Duration::from_secs(600);
/// 最长录制时间。
const LIMIT: Duration = Duration::from_secs(30 * 60);
const FAILED: &str = "Failed to record the screen";
const DISCONNECTED: &str = "Failed to record the screen - Lost connection to the device";
/// 模拟器控制台允许的最高码率。
const MAX_EMULATOR_MBPS: usize = 25;

pub struct Options {
    pub serial: String,
    pub sdk: i32,
    /// 使用模拟器自带的录屏功能。
    pub emulator: bool,
    /// 与屏幕大小的百分比。
    pub scale: usize,
    /// 单位为 Mbps。
    pub bit_rate: usize,
    pub show_taps: bool,
    /// 保存的位置，已存在时在名称后加上编号。
    pub file: PathBuf,
}

/// 录制的进展。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Progress {
    Started,
    /// 录制已经结束，正在取回录像。
    Saving,
}

pub struct Recorder {
    adb: Adb,
    options: Options,
    state: Mutex<State>,
}

/// 正在进行的录制。
#[derive(Default)]
struct State {
    source: Option<Source>,
    /// 已要求停止，可能早于录制开始。
    stopping: bool,
}

enum Source {
    /// 设备上录屏进程的编号。
    Device(String),
    Emulator(Sender<()>),
}

impl Recorder {
    pub fn new(adb: Adb, options: Options) -> Self {
        Self { adb, options, state: Mutex::default() }
    }

    /// 录制直到 [`Self::stop`] 或到达时限，返回保存的文件，失败时返回给用户的说明。
    pub fn run(&self, on_progress: impl FnMut(Progress)) -> Result<PathBuf, String> {
        let previous = self.set_show_touches();
        let result = if self.options.emulator { self.record_emulator(on_progress) } else { self.record_device(on_progress) };
        if let Some(previous) = previous
            && let Err(e) = self.shell(TIMEOUT, &show_touches(previous))
        {
            crate::log::warn("Failed to restore show taps", e);
        }
        result
    }

    /// 结束录制，文件由 [`Self::run`] 保存。
    pub fn stop(&self) {
        let command = {
            let mut state = self.state();
            state.stopping = true;
            match &state.source {
                Some(Source::Device(process)) => format!("kill -INT {process}"),
                Some(Source::Emulator(stop)) => {
                    // 接收方已离开说明录制已经结束。
                    let _ = stop.send(());
                    return;
                }
                None => return,
            }
        };
        if let Err(e) = self.shell(TIMEOUT, &command) {
            crate::log::warn("Failed to stop recording", e);
        }
    }

    fn started(&self, source: Source) {
        let stopping = {
            let mut state = self.state();
            state.source = Some(source);
            state.stopping
        };
        if stopping {
            self.stop();
        }
    }

    /// 之后不能再停止：设备可能已把进程编号分给其他程序。
    fn ended(&self) {
        self.state().source = None;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn shell(&self, timeout: Duration, command: &str) -> Result<String, crate::adb::Error> {
        self.adb.run(timeout, &["-s", &self.options.serial, "shell", command])
    }

    /// 执行模拟器控制台的命令，返回说明失败原因的文字。
    fn console(&self, timeout: Duration, command: &[&str]) -> Result<String, String> {
        let output = self.adb.run(timeout, &[&["-s", self.options.serial.as_str(), "emu"], command].concat()).map_err(|e| e.to_string())?;
        match output.lines().find_map(|line| line.strip_prefix("KO")) {
            Some(reason) => Err(reason.trim_start_matches([':', ' ']).to_owned()),
            None => Ok(output),
        }
    }

    /// 按选项显示或隐藏触摸操作，返回原来的设置，没有更改时为 `None`。
    fn set_show_touches(&self) -> Option<bool> {
        let show = self.options.show_taps;
        let known = self.shell(TIMEOUT, "settings get system show_touches").map(|text| text.trim() == "1");
        let changed = known.and_then(|before| {
            if before == show {
                return Ok(None);
            }
            self.shell(TIMEOUT, &show_touches(show)).map(|_| Some(before))
        });
        changed.unwrap_or_else(|e| {
            crate::log::warn(format_args!("Failed to set show taps to {show}"), e);
            None
        })
    }

    /// 缩小时的画面大小，不缩小或查不到时由录屏程序决定。
    fn size(&self) -> Option<String> {
        if self.options.scale == 100 {
            return None;
        }
        match self.shell(TIMEOUT, "wm size") {
            Ok(text) => scaled_size(&text, self.options.scale),
            Err(e) => {
                crate::log::warn("Failed to get device screen size", e);
                None
            }
        }
    }

    fn record_device(&self, mut on_progress: impl FnMut(Progress)) -> Result<PathBuf, String> {
        let remote = format!("/sdcard/screen-recording-{}.mp4", now_millis());
        let mut command = String::from("echo $$; exec screenrecord");
        if let Some(size) = self.size() {
            command += &format!(" --size {size}");
        }
        command += &format!(" --bit-rate {}", self.options.bit_rate * 1_000_000);
        // 旧系统不接受更长的时限，默认就是三分钟。
        if self.options.sdk >= 34 {
            command += &format!(" --time-limit {}", LIMIT.as_secs());
        }
        let mut running =
            self.adb.start(&["-s", &self.options.serial, "shell", &format!("{command} {remote}")]).map_err(|e| failure(&e.to_string()))?;
        running.input = None;
        let mut output = BufReader::new(running.output.try_clone().map_err(|e| failure(&e.to_string()))?);
        let mut text = String::new();
        // 读取中断与命令结束相同，由后面的检查判断是否成功。
        let _ = output.read_line(&mut text);
        let process = text.trim().to_owned();
        if process.parse::<u32>().is_err() {
            let _ = output.read_to_string(&mut text);
            return Err(failure(&text));
        }
        self.started(Source::Device(process));
        on_progress(Progress::Started);
        text.clear();
        let _ = output.read_to_string(&mut text);
        let succeeded = running.wait().is_ok_and(|status| status.success());
        self.ended();
        on_progress(Progress::Saving);

        let listed = self.shell(TIMEOUT, &format!("ls {remote}")).map_err(|e| e.to_string());
        let (Ok(output) | Err(output)) = &listed;
        if output.contains("No such file") {
            return Err(failure(&text));
        }
        if let Err(e) = listed {
            crate::log::warn("Failed to find the recording", e);
            return Err(DISCONNECTED.to_owned());
        }
        if !succeeded || text.contains("ERROR:") {
            self.remove_remote(&remote);
            return Err(failure(&text));
        }
        let pull = |to: &Path| {
            let to = to.to_string_lossy();
            self.adb.run(PULL_TIMEOUT, &["-s", &self.options.serial, "pull", &remote, &to]).map(drop).map_err(|e| e.to_string())
        };
        // 保存失败时设备上的文件是唯一的一份，不删除。
        let file = self.save(pull).map_err(|e| format!("{e}\nThe recording is still on the device: {remote}"))?;
        self.remove_remote(&remote);
        Ok(file)
    }

    fn remove_remote(&self, file: &str) {
        if let Err(e) = self.shell(TIMEOUT, &format!("rm -f {file}")) {
            crate::log::warn(format_args!("Failed to delete {file}"), e);
        }
    }

    fn record_emulator(&self, mut on_progress: impl FnMut(Progress)) -> Result<PathBuf, String> {
        let folder = self.console(TIMEOUT, &["avd", "path"]).map_err(|e| failure(&e))?;
        let file = Path::new(folder.lines().next().unwrap_or_default().trim()).join(format!("screen-recording-{}.webm", now_millis()));
        let bit_rate = (self.options.bit_rate.min(MAX_EMULATOR_MBPS) * 1_000_000).to_string();
        let time_limit = LIMIT.as_secs().to_string();
        let size = self.size();
        let path = file.to_string_lossy();
        let mut command = vec!["screenrecord", "start"];
        if let Some(size) = &size {
            command.extend(["--size", size]);
        }
        command.extend(["--bit-rate", &bit_rate, "--time-limit", &time_limit, &path]);
        self.console(TIMEOUT, &command).map_err(|e| failure(&e))?;
        let (stop, stopped) = mpsc::channel();
        self.started(Source::Emulator(stop));
        on_progress(Progress::Started);
        // 到达时限时模拟器自行停止。
        let _ = stopped.recv_timeout(LIMIT);
        self.ended();
        on_progress(Progress::Saving);
        if let Err(e) = self.console(TIMEOUT, &["screenrecord", "stop"]) {
            crate::log::warn("Failed to stop recording", e);
        }
        if !file.is_file() {
            return Err(FAILED.to_owned());
        }
        // 保存失败时这是唯一的一份，不删除。
        let saved = self.save(|to| fs::copy(&file, to).map(drop).map_err(|e| e.to_string()));
        let saved = saved.map_err(|e| format!("{e}\nThe recording is still at {}", file.display()))?;
        remove(&file);
        Ok(saved)
    }

    /// 由 `write` 写入临时文件，成功后再改为最终的名称。
    fn save(&self, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
        let file = unused(self.options.file.clone());
        let mut part = file.clone();
        part.as_mut_os_string().push(".part");
        let folder = file.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| e.to_string());
        let result = folder.and_then(|()| write(&part)).and_then(|()| fs::rename(&part, &file).map_err(|e| e.to_string()));
        result.map(|()| file.clone()).map_err(|e| {
            crate::log::warn(format_args!("Failed to save {}", file.display()), e);
            remove(&part);
            format!("Failed to save screen recording to {}", file.display())
        })
    }
}

fn show_touches(show: bool) -> String {
    format!("settings put system show_touches {}", u8::from(show))
}

/// 删除可能不存在的临时文件。
fn remove(file: &Path) {
    if file.exists()
        && let Err(e) = fs::remove_file(file)
    {
        crate::log::warn(format_args!("Failed to delete {}", file.display()), e);
    }
}

/// 由录屏程序的输出得到失败的说明。
pub fn failure(output: &str) -> String {
    let cause = output.split_once("ERROR:").map_or(output, |(_, cause)| cause).trim();
    if cause.is_empty() { FAILED.to_owned() } else { format!("{FAILED} - {cause}") }
}

/// 编码器要求边长是 16 的倍数。
fn scaled_size(wm_size: &str, scale: usize) -> Option<String> {
    let found = regex!(r"(\d+)x(\d+)").captures(wm_size)?;
    let side = |index: usize| found[index].parse::<usize>().ok().map(|side| (side * scale + 800) / 1600 * 16);
    Some(format!("{}x{}", side(1)?, side(2)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_to_multiples_of_16() {
        assert_eq!(scaled_size("Physical size: 1080x2400\n", 50).as_deref(), Some("544x1200"));
        assert_eq!(scaled_size("Physical size: 1080x2400\n", 37).as_deref(), Some("400x896"));
        assert_eq!(scaled_size("error", 50), None);
    }

    #[test]
    fn explains_failures() {
        assert_eq!(failure(" \n"), FAILED);
        assert_eq!(failure("ERROR: unable to configure codec\n"), "Failed to record the screen - unable to configure codec");
    }

    /// 用脚本代替 adb，返回它所在的临时目录。
    #[cfg(unix)]
    fn fake_adb(name: &str, script: &str) -> (PathBuf, Adb) {
        use std::os::unix::fs::PermissionsExt;

        let folder = std::env::temp_dir().join(format!("winc-recorder-{name}-{}", std::process::id()));
        let tools = folder.join("platform-tools");
        fs::create_dir_all(&tools).unwrap();
        fs::write(tools.join("adb"), script).unwrap();
        fs::set_permissions(tools.join("adb"), fs::Permissions::from_mode(0o755)).unwrap();
        let adb = Adb::find(folder.to_str(), &folder).unwrap();
        (folder, adb)
    }

    #[cfg(unix)]
    #[test]
    fn keeps_emulator_recording_when_saving_fails() {
        let script = r#"#!/bin/sh
root=$(dirname "$0")/..
case "$*" in
    *"avd path") echo "$root" ;;
    *"screenrecord start"*) for file; do :; done; echo video > "$file" ;;
esac
"#;
        let (folder, adb) = fake_adb("emulator", script);
        // 目录的位置上是一个文件，不能保存。
        fs::write(folder.join("out"), "").unwrap();
        let options = Options {
            serial: String::from("s"),
            sdk: 34,
            emulator: true,
            scale: 100,
            bit_rate: 4,
            show_taps: false,
            file: folder.join("out/a.webm"),
        };
        let recorder = Recorder::new(adb, options);
        recorder.stop();
        let error = recorder.run(|_| {}).unwrap_err();
        let kept = error.rsplit_once(" still at ").map(|(_, file)| fs::read_to_string(file).unwrap());
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(kept.as_deref(), Some("video\n"), "{error}");
    }

    /// 从开始到取回文件的过程。
    #[cfg(unix)]
    #[test]
    fn records_and_restores_settings() {
        let script = r#"#!/bin/sh
root=$(dirname "$0")/..
shift 2
echo "$*" >> "$root/calls"
case "$*" in
    "shell settings get"*) echo 0 ;;
    "shell echo"*) echo 123; while [ ! -e "$root/stop" ]; do sleep 0.05; done ;;
    "shell kill -INT 123") touch "$root/stop" ;;
    "shell ls"*) echo "${2#ls }" ;;
    pull*) echo video > "$3" ;;
esac
"#;
        let (folder, adb) = fake_adb("device", script);
        let options = Options {
            serial: String::from("s"),
            sdk: 34,
            emulator: false,
            scale: 100,
            bit_rate: 4,
            show_taps: true,
            file: folder.join("out/a.mp4"),
        };
        let recorder = Recorder::new(adb, options);
        // 开始前的停止请求在开始后立即生效。
        recorder.stop();
        let mut progress = Vec::new();
        let result = recorder.run(|step| progress.push(step));
        // 结束后的停止请求不会影响设备上的其他进程。
        recorder.stop();
        assert_eq!(progress, [Progress::Started, Progress::Saving]);
        let calls = fs::read_to_string(folder.join("calls")).unwrap();
        let saved: Vec<_> = fs::read_dir(folder.join("out")).unwrap().flatten().map(|file| file.file_name()).collect();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(result, Ok(folder.join("out/a.mp4")));
        assert_eq!(saved, ["a.mp4"]);
        assert_eq!(calls.matches("kill -INT").count(), 1, "{calls}");
        assert!(calls.contains("exec screenrecord --bit-rate 4000000 --time-limit 1800 /sdcard/screen-recording-"), "{calls}");
        assert!(calls.contains("shell rm -f /sdcard/screen-recording-"), "{calls}");
        let touches: Vec<_> = calls.lines().filter(|line| line.contains("show_touches")).collect();
        assert_eq!(touches.len(), 3, "{calls}");
        assert!(touches[1].ends_with("show_touches 1") && touches[2].ends_with("show_touches 0"), "{calls}");
    }
}
