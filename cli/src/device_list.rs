//! 可以选择的设备，供 Winc 的对话框使用。

use std::fmt::Write as _;
use std::time::Duration;

use crate::adb::Adb;
use crate::context::Context;
use crate::device::{self, Device};
use crate::emulator;

const TIMEOUT: Duration = Duration::from_secs(10);

/// 每行一台设备：序列号、制表符与名称。
///
/// 选项 `--stopped` 为 `true` 时用来选择以后使用的设备：序列号改为 [`Device::id`]，模拟器关闭后仍指同一台，并随后列出未启动的模拟器。
pub fn print(context: &Context) -> Result<String, String> {
    let adb = context.adb()?;
    let serials = serials(adb)?;
    let with_stopped = context.option("--stopped") == "true";
    let mut out = String::new();
    let mut running = Vec::new();
    // 同时查询，个别设备没有响应时不影响其他设备。
    std::thread::scope(|scope| {
        let queries: Vec<_> = serials.iter().map(|serial| scope.spawn(move || Device::query(adb, serial, TIMEOUT))).collect();
        for (serial, query) in serials.iter().zip(queries) {
            let Ok(Ok(device)) = query.join() else {
                let _ = writeln!(out, "{serial}\t{serial}");
                continue;
            };
            let id = if with_stopped { lasting_id(&device, &running) } else { serial.clone() };
            let _ = writeln!(out, "{id}\t{} · Android {} (API {})", device.name, device.release, device.api);
            running.extend(device.avd);
        }
    });
    if with_stopped && context.emulator.is_some() {
        for device in emulator::avds().into_iter().filter(|avd| !running.contains(&avd.name)).map(Device::of_avd) {
            let _ = writeln!(out, "{}\t{} · API {}", device.id().unwrap_or_default(), device.name, device.api);
        }
    }
    Ok(out)
}

/// 见 [`Device::id`]。同一个虚拟设备只读地运行了多份时，其余的只能用序列号区分。`listed` 是已经列出的虚拟设备。
fn lasting_id(device: &Device, listed: &[String]) -> String {
    let repeated = device.avd.as_ref().is_some_and(|avd| listed.contains(avd));
    let id = if repeated { device.serial().map(str::to_owned) } else { device.id() };
    id.unwrap_or_default()
}

/// 选项 `--serial` 指定的设备的序列号，没有指定时为唯一的一台。
pub fn selected(context: &Context) -> Result<String, String> {
    choose(context.option("--serial"), serials(context.adb()?)?)
}

/// 已连接设备的序列号。
pub fn serials(adb: &Adb) -> Result<Vec<String>, String> {
    let list = adb.run(TIMEOUT, &["devices"]).map_err(|e| e.to_string())?;
    Ok(listed(&list).filter(|(_, state)| *state == "device").map(|(serial, _)| serial.to_owned()).collect())
}

/// adb 是否列出这台设备，不论状态。
pub fn is_listed(adb: &Adb, serial: &str) -> bool {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    listed(&list).any(|(other, _)| other == serial)
}

/// 正在运行 `avd` 的模拟器的序列号，包括系统还没有启动完成的。
pub fn running(adb: &Adb, avd: &str) -> Option<String> {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    let mut emulators = listed(&list).map(|(serial, _)| serial).filter(|serial| serial.starts_with("emulator-"));
    emulators.find(|serial| device::avd_name(adb, serial, TIMEOUT).as_deref() == Some(avd)).map(str::to_owned)
}

/// `adb devices` 列出的序列号与状态。
fn listed(list: &str) -> impl Iterator<Item = (&str, &str)> {
    list.lines().filter_map(|line| line.trim_end().split_once('\t'))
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
    fn remembers_emulators_by_name() {
        let emulator = |serial| Device::of_properties(serial, "[ro.boot.qemu.avd_name]: [P]\n");
        assert_eq!(lasting_id(&emulator("emulator-5554"), &[]), "AVD:P");
        assert_eq!(lasting_id(&emulator("emulator-5556"), &[String::from("P")]), "emulator-5556");
        assert_eq!(lasting_id(&Device::of_properties("abc", ""), &[]), "abc");
    }

    #[test]
    fn chooses_devices() {
        let list = "* daemon started successfully\nList of devices attached\nemulator-5554\tdevice\nabc\toffline\nd1\tunauthorized\nx:5555\tdevice\r\n\n";
        let states = [("emulator-5554", "device"), ("abc", "offline"), ("d1", "unauthorized"), ("x:5555", "device")];
        assert_eq!(listed(list).collect::<Vec<_>>(), states);
        let serials = vec![String::from("emulator-5554"), String::from("x:5555")];
        assert_eq!(choose("x:5555", serials.clone()).as_deref(), Ok("x:5555"));
        assert!(choose("abc", serials.clone()).is_err());
        assert!(choose("", serials.clone()).is_err());
        assert_eq!(choose("", serials[..1].to_vec()).as_deref(), Ok("emulator-5554"));
        assert!(choose("", Vec::new()).is_err());
    }
}
