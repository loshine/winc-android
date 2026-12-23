//! 截图与录屏，选项由 Winc 的对话框填写。截图的结果写到标准输出，由 Winc 显示为通知；录屏的过程见 [`recording`]。

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Local;

use crate::adb::{self, Adb};
use crate::desktop;
use crate::device::Device;
use crate::picture::{Picture, find_png};
use crate::recorder::{self, Recorder};
use crate::recording;
use crate::save;

const TIMEOUT: Duration = Duration::from_secs(10);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);

/// 命令行选项，值为空时视为未设置。
pub struct Capture<'a> {
    pub adb: Option<Adb>,
    pub project: &'a Path,
    pub options: &'a HashMap<String, String>,
}

impl Capture<'_> {
    /// 执行 `--run` 指定的操作，返回显示给用户的文字。
    pub fn run(&self, action: &str) -> Result<String, String> {
        match action {
            "devices" => self.devices(),
            "screenshot" => self.screenshot(),
            "recording" => recording::run(),
            "recorder" => {
                let (device, recorder) = self.recorder()?;
                recording::serve(&device.name, recorder, |file| self.finish(file))
            }
            _ => Err(format!("Unknown action: {action}")),
        }
    }

    fn option(&self, name: &str) -> &str {
        self.options.get(name).map_or("", |value| value.trim())
    }

    fn percent(&self) -> usize {
        self.option("--scale").parse().map_or(100, |scale: usize| scale.clamp(1, 100))
    }

    fn adb(&self) -> Result<&Adb, String> {
        self.adb.as_ref().ok_or_else(|| adb::NOT_FOUND.to_owned())
    }

    /// 每行一台设备：序列号、制表符与名称。
    fn devices(&self) -> Result<String, String> {
        let adb = self.adb()?;
        let serials = serials(adb)?;
        let mut out = String::new();
        // 同时查询，个别设备没有响应时不影响其他设备。
        std::thread::scope(|scope| {
            let queries: Vec<_> = serials.iter().map(|serial| scope.spawn(move || Device::query(adb, serial, TIMEOUT))).collect();
            for (serial, query) in serials.iter().zip(queries) {
                let label = match query.join() {
                    Ok(Ok(device)) => format!("{} · Android {} (API {})", device.name, device.release, device.api),
                    _ => serial.clone(),
                };
                let _ = writeln!(out, "{serial}\t{label}");
            }
        });
        Ok(out)
    }

    /// 选中的设备的序列号，没有选择时为唯一的一台。
    fn serial(&self) -> Result<String, String> {
        choose(self.option("--serial"), serials(self.adb()?)?)
    }

    fn file(&self, extension: &str) -> Result<PathBuf, String> {
        save::file(self.option("--folder"), self.option("--name"), extension, self.project, &Local::now())
    }

    fn screenshot(&self) -> Result<String, String> {
        let failed = |e: &dyn std::fmt::Display| format!("Failed to take a screenshot - {e}");
        // 先检查文件名，不必等截图完成才报告。
        let file = self.file("png")?;
        let serial = self.serial()?;
        let output = self.adb()?.run_bytes(CAPTURE_TIMEOUT, &["-s", &serial, "exec-out", "screencap", "-p"]).map_err(|e| failed(&e))?;
        let png = find_png(&output).ok_or_else(|| failed(&String::from_utf8_lossy(&output).trim()))?;
        let picture = Picture::decode(png).map_err(|e| failed(&e))?;
        let percent = self.percent();
        let scaled = if percent == 100 { None } else { Some(picture.scaled(percent).encode().map_err(|e| failed(&e))?) };
        let png = scaled.as_deref().unwrap_or(png);

        if self.option("--after") == "copy" {
            let copied = desktop::copy_image(png).map(|()| String::from("Copied to clipboard"));
            return copied.map_err(|e| format!("Failed to copy the screenshot - {e}"));
        }
        let file = save::unused(file);
        let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
        folder.and_then(|()| fs::write(&file, png)).map_err(|e| format!("Failed to save {} - {e}", file.display()))?;
        self.finish(&file)
    }

    /// 保存之后的操作，返回文件的位置。
    fn finish(&self, file: &Path) -> Result<String, String> {
        let result = match self.option("--after") {
            "show" => desktop::show_in_folder(file),
            "none" => Ok(()),
            _ => desktop::open_with_default(file),
        };
        result.map(|()| file.display().to_string()).map_err(|e| format!("Saved to {}, but it could not be opened - {e}", file.display()))
    }

    /// 选中的设备与按选项录制它的录屏。
    fn recorder(&self) -> Result<(Device, Recorder), String> {
        let adb = self.adb()?;
        let device = Device::query(adb, &self.serial()?, TIMEOUT).map_err(|e| e.to_string())?;
        let emulator = device.is_emulator() && self.option("--emulator") == "true";
        let options = recorder::Options {
            serial: device.serial().unwrap_or_default().to_owned(),
            sdk: device.sdk(),
            emulator,
            scale: self.percent(),
            bit_rate: self.option("--bit-rate").parse().map_or(4, |rate: usize| rate.clamp(1, 32)),
            show_taps: self.option("--show-taps") == "true",
            file: self.file(if emulator { "webm" } else { "mp4" })?,
        };
        Ok((device, Recorder::new(adb.clone(), options)))
    }
}

/// 已连接设备的序列号。
fn serials(adb: &Adb) -> Result<Vec<String>, String> {
    adb.run(TIMEOUT, &["devices"]).map(|list| online(&list)).map_err(|e| e.to_string())
}

fn online(list: &str) -> Vec<String> {
    list.lines().filter_map(|line| line.trim_end().strip_suffix("\tdevice")).map(str::to_owned).collect()
}

fn choose(wanted: &str, mut serials: Vec<String>) -> Result<String, String> {
    if !wanted.is_empty() {
        return serials.into_iter().find(|serial| serial == wanted).ok_or_else(|| format!("{wanted} is not connected"));
    }
    match serials.len() {
        0 => Err(String::from("No connected devices")),
        1 => Ok(serials.remove(0)),
        _ => Err(format!("Several devices are connected. Select one of them: {}", serials.join(", "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_devices() {
        let list = "* daemon started successfully\nList of devices attached\nemulator-5554\tdevice\nabc\toffline\nd1\tunauthorized\nx:5555\tdevice\r\n\n";
        let serials = online(list);
        assert_eq!(serials, ["emulator-5554", "x:5555"]);
        assert_eq!(choose("x:5555", serials.clone()).as_deref(), Ok("x:5555"));
        assert!(choose("abc", serials.clone()).is_err());
        assert!(choose("", serials.clone()).is_err());
        assert_eq!(choose("", serials[..1].to_vec()).as_deref(), Ok("emulator-5554"));
        assert!(choose("", Vec::new()).is_err());
    }
}
