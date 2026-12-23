//! 选择运行应用所用的设备与变体，按项目记住。

use std::time::Duration;

use crate::context::Context;
use crate::device::{AVD_PREFIX, Device, avd_title};
use crate::gradle;

use super::saved::Saved;
use super::target::ALL;

const TIMEOUT: Duration = Duration::from_secs(5);

/// 子命令 `select-device`。选项 `--device` 见 [`Device::id`]，也可以是 [`ALL`]，为空时自动决定。
pub fn device(context: &Context) -> Result<String, String> {
    let id = context.option("--device");
    Saved::update(&gradle::find(context)?, |saved| id.clone_into(&mut saved.device)).map_err(not_saved)?;
    let name = if let Some(avd) = id.strip_prefix(AVD_PREFIX) {
        avd_title(avd)
    } else if id.is_empty() {
        return Ok(String::from("The device will be chosen automatically"));
    } else if id == ALL {
        String::from("all connected devices")
    } else {
        // 名称只用来显示，设备可能刚刚断开。
        let device = context.adb().ok().and_then(|adb| Device::query(adb, id, TIMEOUT).ok());
        device.map_or_else(|| id.to_owned(), |device| device.name)
    };
    Ok(format!("The app will run on {name}"))
}

fn not_saved(e: std::io::Error) -> String {
    format!("The selection was not saved - {e}")
}

/// 子命令 `select-variant`。选项 `--variant` 见 [`gradle::Variant::id`]，为空时自动决定。
pub fn variant(context: &Context) -> Result<String, String> {
    let id = context.option("--variant");
    let id = if id == gradle::AUTO { "" } else { id };
    Saved::update(&gradle::find(context)?, |saved| id.clone_into(&mut saved.variant)).map_err(not_saved)?;
    Ok(if id.is_empty() { String::from("The default variant will be used") } else { format!("The variant {id} will be used") })
}
