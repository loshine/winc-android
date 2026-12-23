//! 截图与录屏，选项由 Winc 的对话框填写。截图的结果写到标准输出，由 Winc 显示为通知；录屏的过程见 [`recording`]。

mod picture;
mod recorder;
mod recording;
mod save;

use std::fmt::Display;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Local;

use crate::context::Context;
use crate::desktop;
use crate::device::Device;
use crate::device_list;
use picture::{Picture, find_png};
use recorder::Recorder;

const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(30);

/// 录制进程的子命令，只由 [`recording`] 使用。
pub const RECORDER: &str = "recorder";

pub fn screenshot(context: &Context) -> Result<String, String> {
    let failed = |e: &dyn Display| format!("Failed to take a screenshot - {e}");
    // 先检查文件名，不必等截图完成才报告。
    let file = file(context, "png")?;
    let serial = device_list::selected(context)?;
    let output = context.adb()?.run_bytes(CAPTURE_TIMEOUT, &["-s", &serial, "exec-out", "screencap", "-p"]).map_err(|e| failed(&e))?;
    let png = find_png(&output).ok_or_else(|| failed(&String::from_utf8_lossy(&output).trim()))?;
    let picture = Picture::decode(png).map_err(|e| failed(&e))?;
    let percent = percent(context);
    let scaled = if percent == 100 { None } else { Some(picture.scaled(percent).encode().map_err(|e| failed(&e))?) };
    let png = scaled.as_deref().unwrap_or(png);

    if context.option("--after") == "copy" {
        let copied = desktop::copy_image(png).map(|()| String::from("Copied to clipboard"));
        return copied.map_err(|e| format!("Failed to copy the screenshot - {e}"));
    }
    let file = save::unused(file);
    let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
    folder.and_then(|()| fs::write(&file, png)).map_err(|e| format!("Failed to save {} - {e}", file.display()))?;
    finish(context, &file)
}

/// 在终端中显示录屏的过程。
pub fn recording() -> Result<String, String> {
    recording::run()
}

/// 在单独的进程中录制，见 [`recording`]。
pub fn recorder(context: &Context) -> Result<String, String> {
    let adb = context.adb()?;
    let device = Device::query(adb, &device_list::selected(context)?, QUERY_TIMEOUT).map_err(|e| e.to_string())?;
    let emulator = device.is_emulator() && context.option("--emulator") == "true";
    let options = recorder::Options {
        serial: device.serial().unwrap_or_default().to_owned(),
        sdk: device.sdk(),
        emulator,
        scale: percent(context),
        bit_rate: context.option("--bit-rate").parse().map_or(4, |rate: usize| rate.clamp(1, 32)),
        show_taps: context.option("--show-taps") == "true",
        file: file(context, if emulator { "webm" } else { "mp4" })?,
    };
    recording::serve(&device.name, Recorder::new(adb.clone(), options), |file| finish(context, file))
}

fn percent(context: &Context) -> usize {
    context.option("--scale").parse().map_or(100, |scale: usize| scale.clamp(1, 100))
}

fn file(context: &Context, extension: &str) -> Result<PathBuf, String> {
    save::file(context.option("--folder"), context.option("--name"), extension, &context.root, &Local::now())
}

/// 保存之后的操作，返回文件的位置。
fn finish(context: &Context, file: &Path) -> Result<String, String> {
    let result = match context.option("--after") {
        "show" => desktop::show_in_folder(file),
        "none" => Ok(()),
        _ => desktop::open_with_default(file),
    };
    result.map(|()| file.display().to_string()).map_err(|e| format!("Saved to {}, but it could not be opened - {e}", file.display()))
}
