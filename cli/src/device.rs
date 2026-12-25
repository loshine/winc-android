//! 设备栏中的一项：设备、未启动的模拟器，或导入的日志文件。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::adb::{self, Adb};
use crate::emulator::Avd;
use crate::util::{file_name, regex};

pub const AVD_PREFIX: &str = "AVD:";

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    Serial(String),
    /// 尚未启动的虚拟设备，名称见 [`Device::avd`]。
    Avd,
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Device {
    pub source: Source,
    /// 模拟器运行的虚拟设备的名称。只用于本机的模拟器，经网络连接的可能在其他电脑上，不能由这里启动或控制。
    pub avd: Option<String>,
    pub name: String,
    pub release: String,
    pub api: String,
    /// 支持的处理器架构，优先的在前，没有连接时为空。
    pub abis: Vec<String>,
    pub online: bool,
}

impl Device {
    pub fn of_file(file: &Path) -> Self {
        Self {
            source: Source::File(file.to_owned()),
            avd: None,
            name: file_name(file),
            release: String::new(),
            api: String::new(),
            abis: Vec::new(),
            online: true,
        }
    }

    /// 尚未启动的虚拟设备。
    pub fn of_avd(avd: Avd) -> Self {
        let name = avd_title(&avd.name);
        Self { source: Source::Avd, avd: Some(avd.name), name, release: String::new(), api: avd.api, abis: Vec::new(), online: false }
    }

    /// 向已连接的设备查询。
    pub fn query(adb: &Adb, serial: &str, timeout: Duration) -> Result<Self, adb::Error> {
        let properties = adb.run(timeout, &["-s", serial, "shell", "getprop"])?;
        let mut device = Self::of_properties(serial, &properties);
        // 旧的系统镜像没有写明虚拟设备的名称。
        if device.is_emulator()
            && device.avd.is_none()
            && let Some(avd) = avd_name(adb, serial, timeout)
        {
            device.name = avd_title(&avd);
            device.avd = Some(avd);
        }
        Ok(device)
    }

    /// 由 `getprop` 的输出识别设备。
    pub fn of_properties(serial: &str, getprop: &str) -> Self {
        let props: HashMap<&str, &str> = regex!(r"(?m)^\[(.+?)]: \[(.*?)]\r?$")
            .captures_iter(getprop)
            .map(|found| {
                let (_, [key, value]) = found.extract();
                (key, value)
            })
            .collect();
        let get = |keys: &[&str], fallback| keys.iter().find_map(|key| props.get(key).copied()).unwrap_or(fallback);
        let avd = get(&["ro.boot.qemu.avd_name", "ro.kernel.qemu.avd_name"], "");
        let manufacturer = get(&["ro.product.manufacturer"], "");
        let model = get(&["ro.product.model"], serial);
        let name = if !avd.is_empty() {
            avd_title(avd)
        } else if model.starts_with(manufacturer) {
            model.to_owned()
        } else {
            format!("{manufacturer} {model}")
        };
        // 较旧的系统只有后一个属性。
        let abis = ["ro.product.cpu.abilist", "ro.product.cpu.abi"].iter().flat_map(|key| get(&[key], "").split(','));
        let abis = abis.map(str::trim).filter(|abi| !abi.is_empty()).map(str::to_owned).collect();
        Self {
            source: Source::Serial(serial.to_owned()),
            avd: Some(avd).filter(|avd| !avd.is_empty() && is_local_emulator(serial)).map(str::to_owned),
            name,
            release: trim_zeros(get(&["ro.build.version.release"], "")),
            api: trim_zeros(get(&["ro.build.version.sdk_full", "ro.build.version.sdk"], "")),
            abis,
            online: true,
        }
    }

    /// 是否是同一台设备。模拟器每次启动后序列号可能不同，因此按虚拟设备区分；
    /// 同一个虚拟设备可以只读地同时运行多份，它们各算一台。
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.avd, &other.avd) {
            (Some(a), Some(b)) => a == b && (self.source == other.source || !(self.online && other.online)),
            _ => self.source == other.source,
        }
    }

    /// 用来记住所选设备的文字：虚拟设备为 `AVD:名称`，其他设备为序列号，文件没有。
    pub fn id(&self) -> Option<String> {
        self.avd.as_ref().map(|avd| format!("{AVD_PREFIX}{avd}")).or_else(|| self.serial().map(str::to_owned))
    }

    /// `id` 是否指这台设备，也接受模拟器的序列号。
    pub fn has_id(&self, id: &str) -> bool {
        self.serial() == Some(id) || self.id().as_deref() == Some(id)
    }

    /// 设备的序列号，文件与未启动的模拟器没有。
    pub fn serial(&self) -> Option<&str> {
        match &self.source {
            Source::Serial(serial) => Some(serial),
            Source::Avd | Source::File(_) => None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match &self.source {
            Source::Serial(_) | Source::Avd => None,
            Source::File(file) => Some(file),
        }
    }

    pub fn is_file(&self) -> bool {
        self.file().is_some()
    }

    pub fn is_emulator(&self) -> bool {
        self.avd.is_some() || self.serial().is_some_and(is_local_emulator)
    }

    pub fn sdk(&self) -> i32 {
        let digits = self.api.find(|c: char| !c.is_ascii_digit()).unwrap_or(self.api.len());
        self.api[..digits].parse().unwrap_or(0)
    }

    /// 名称与序列号。离线模拟器的序列号没有意义，不显示。
    pub fn title(&self) -> String {
        match self.serial() {
            Some(serial) if self.online => format!("{} ({serial})", self.name),
            _ => self.name.clone(),
        }
    }

    pub fn version(&self) -> String {
        match (self.release.is_empty(), self.api.is_empty()) {
            _ if self.is_file() => String::new(),
            (true, true) => String::new(),
            (true, false) => format!(" API {}", self.api),
            _ => format!(" Android {}, API {}", self.release, self.api),
        }
    }

    pub fn offline_mark(&self) -> &'static str {
        if self.online { "" } else { " [OFFLINE]" }
    }
}

/// 是否是本机的模拟器的序列号，只有它们能使用模拟器的控制台。
pub fn is_local_emulator(serial: &str) -> bool {
    serial.starts_with("emulator-")
}

/// 向模拟器询问它运行的虚拟设备，系统还没有启动时也能回答。
pub fn avd_name(adb: &Adb, serial: &str, timeout: Duration) -> Option<String> {
    let reply = adb.run(timeout, &["-s", serial, "emu", "avd", "name"]).unwrap_or_else(|e| {
        crate::log::warn(format_args!("Failed to query the AVD of {serial}"), e);
        String::new()
    });
    // 回答的第一行是名称，出错时以 KO 开头。
    reply.lines().map(str::trim).next().filter(|line| !line.is_empty() && !line.starts_with("KO")).map(str::to_owned)
}

pub fn avd_title(avd: &str) -> String {
    avd.replace('_', " ")
}

fn trim_zeros(version: &str) -> String {
    let mut version = version;
    while let Some(shorter) = version.strip_suffix(".0") {
        version = shorter;
    }
    version.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_emulators_after_restart() {
        let avd = |name: &str| Device::of_avd(Avd { name: name.to_owned(), api: String::from("36") });
        let running = |serial: &str| Device::of_properties(serial, "[ro.boot.qemu.avd_name]: [Pixel_9]\n[ro.build.version.sdk]: [36]");
        let stopped = Device { online: false, ..running("emulator-5554") };
        assert_eq!((avd("Pixel_9").title(), avd("Pixel_9").version()), (String::from("Pixel 9"), String::from(" API 36")));
        assert!(avd("Pixel_9").is_same(&running("emulator-5556")));
        assert!(stopped.is_same(&running("emulator-5556")));
        // 只读地运行了两份。
        assert!(!running("emulator-5554").is_same(&running("emulator-5556")));
        // 端口相同，但换了虚拟设备。
        let other = Device { source: Source::Serial(String::from("emulator-5554")), ..avd("Other") };
        assert!(!stopped.is_same(&other));
        assert_eq!(running("emulator-5554").id().as_deref(), Some("AVD:Pixel_9"));
        assert!(running("emulator-5554").has_id("emulator-5554") && avd("Pixel_9").has_id("AVD:Pixel_9"));
        assert!(!avd("Pixel_9").has_id("Pixel_9"));
        // 经网络连接的与本机同名的虚拟设备无关。
        let remote = running("host:5555");
        assert_eq!((&*remote.name, remote.id().as_deref(), remote.is_emulator()), ("Pixel 9", Some("host:5555"), false));
        assert!(!remote.is_same(&avd("Pixel_9")));
    }
}
