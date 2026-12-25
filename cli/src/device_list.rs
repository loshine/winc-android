//! 可以选择的设备，供 Winc 的对话框使用。

use std::fmt::Write as _;
use std::time::Duration;

use crate::adb::Adb;
use crate::context::Context;
use crate::device::{self, Device, is_local_emulator};
use crate::emulator;
use crate::util::in_parallel;

const TIMEOUT: Duration = Duration::from_secs(10);
/// 启动脚本在列表中写出的说明行的值，选中时与没有选择相同。
const NOTE: &str = ":";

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
    let adb = context.adb()?;
    let (wanted, serials) = (chosen(context, "--serial"), serials(adb)?);
    choose(wanted, if wanted.is_empty() { distinct(adb, serials) } else { serials })
}

/// 在对话框中选择的设备，没有选择或选中说明行时为空。
pub fn chosen<'a>(context: &'a Context, option: &str) -> &'a str {
    Some(context.option(option)).filter(|id| *id != NOTE).unwrap_or_default()
}

/// 已连接设备的序列号。
pub fn serials(adb: &Adb) -> Result<Vec<String>, String> {
    Ok(states(adb)?.into_iter().filter(|(_, state)| state == READY).map(|(serial, _)| serial).collect())
}

/// 可以使用的设备的状态，其他状态见 [`explain`]。
pub const READY: &str = "device";

/// adb 列出的所有设备的序列号与状态。
pub fn states(adb: &Adb) -> Result<Vec<(String, String)>, String> {
    let list = adb.run(TIMEOUT, &["devices"]).map_err(|e| e.to_string())?;
    Ok(listed(&list).map(|(serial, state)| (serial.to_owned(), state.to_owned())).collect())
}

/// 设备不能使用的原因。
pub fn explain(serial: &str, state: &str) -> String {
    if matches!(state, "unauthorized" | "authorizing") {
        return format!("{serial} does not allow USB debugging from this computer yet. Unlock it and confirm the dialog.");
    }
    if state.starts_with("no permissions") {
        return format!("{serial} cannot be used by this user. Check the udev rules for Android devices.");
    }
    if is_local_emulator(serial) { format!("{serial} is still starting.") } else { format!("{serial} is not ready ({state}).") }
}

/// 同一台手机可能同时经 USB 与网络连接，只留下经 USB 连接的。
pub fn distinct(adb: &Adb, serials: Vec<String>) -> Vec<String> {
    if !serials.iter().any(|serial| is_network(serial)) || serials.iter().all(|serial| is_network(serial)) {
        return serials;
    }
    let hardware = in_parallel(serials.iter().collect(), |serial| {
        let query = || adb.run(TIMEOUT, &["-s", serial, "shell", "getprop ro.serialno"]).ok();
        if is_network(serial) { query().map(|text| text.trim().to_owned()) } else { None }
    });
    let repeated = |hardware: &Option<String>| hardware.as_ref().is_some_and(|hardware| serials.contains(hardware));
    serials.iter().zip(&hardware).filter(|(_, hardware)| !repeated(hardware)).map(|(serial, _)| serial.clone()).collect()
}

/// 形如 `192.168.0.2:5555` 或 `adb-序列号-xxxx._adb-tls-connect._tcp`。
fn is_network(serial: &str) -> bool {
    serial.contains(':') || serial.contains("._tcp")
}

/// adb 是否列出这台设备，不论状态。
pub fn is_listed(adb: &Adb, serial: &str) -> bool {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    listed(&list).any(|(other, _)| other == serial)
}

/// 正在运行 `avd` 的模拟器的序列号，包括系统还没有启动完成的。
pub fn running(adb: &Adb, avd: &str) -> Option<String> {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    let mut emulators = listed(&list).map(|(serial, _)| serial).filter(|serial| is_local_emulator(serial));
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
