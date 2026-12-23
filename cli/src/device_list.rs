//! 可以选择的设备，供 Winc 的对话框使用。

use std::fmt::Write as _;
use std::time::Duration;

use crate::adb::Adb;
use crate::context::Context;
use crate::device::{self, Device};
use crate::emulator;

const TIMEOUT: Duration = Duration::from_secs(10);

/// 每行一台设备：序列号、制表符与名称。选项 `--stopped` 为 `true` 时，随后列出未启动的模拟器，见 [`Device::id`]。
pub fn print(context: &Context) -> Result<String, String> {
    let adb = context.adb()?;
    let serials = serials(adb)?;
    let mut out = String::new();
    let mut running = Vec::new();
    // 同时查询，个别设备没有响应时不影响其他设备。
    std::thread::scope(|scope| {
        let queries: Vec<_> = serials.iter().map(|serial| scope.spawn(move || Device::query(adb, serial, TIMEOUT))).collect();
        for (serial, query) in serials.iter().zip(queries) {
            let label = match query.join() {
                Ok(Ok(device)) => {
                    let label = format!("{} · Android {} (API {})", device.name, device.release, device.api);
                    running.extend(device.avd);
                    label
                }
                _ => serial.clone(),
            };
            let _ = writeln!(out, "{serial}\t{label}");
        }
    });
    if context.option("--stopped") == "true" && context.emulator.is_some() {
        for device in emulator::avds().into_iter().filter(|avd| !running.contains(&avd.name)).map(Device::of_avd) {
            let _ = writeln!(out, "{}\t{} · API {}", device.id().unwrap_or_default(), device.name, device.api);
        }
    }
    Ok(out)
}

/// 选项 `--serial` 指定的设备的序列号，没有指定时为唯一的一台。
pub fn selected(context: &Context) -> Result<String, String> {
    choose(context.option("--serial"), serials(context.adb()?)?)
}

/// 已连接设备的序列号。
pub fn serials(adb: &Adb) -> Result<Vec<String>, String> {
    adb.run(TIMEOUT, &["devices"]).map(|list| online(&list)).map_err(|e| e.to_string())
}

/// 正在运行 `avd` 的模拟器的序列号，包括系统还没有启动完成的。
pub fn running(adb: &Adb, avd: &str) -> Option<String> {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    let serials = list.lines().filter_map(|line| line.split_once('\t')).map(|(serial, _)| serial);
    let mut emulators = serials.filter(|serial| serial.starts_with("emulator-"));
    emulators.find(|serial| device::avd_name(adb, serial, TIMEOUT).as_deref() == Some(avd)).map(str::to_owned)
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
