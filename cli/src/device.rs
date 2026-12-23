//! 设备栏中的一项：设备，或导入的日志文件。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::adb::{self, Adb};
use crate::util::{file_name, regex};

#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    Serial(String),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Device {
    pub source: Source,
    pub name: String,
    pub release: String,
    pub api: String,
    pub online: bool,
}

impl Device {
    pub fn of_file(file: &Path) -> Self {
        Self { source: Source::File(file.to_owned()), name: file_name(file), release: String::new(), api: String::new(), online: true }
    }

    /// 向已连接的设备查询。
    pub fn query(adb: &Adb, serial: &str, timeout: Duration) -> Result<Self, adb::Error> {
        adb.run(timeout, &["-s", serial, "shell", "getprop"]).map(|properties| Self::of_properties(serial, &properties))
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
            avd.replace('_', " ")
        } else if model.starts_with(manufacturer) {
            model.to_owned()
        } else {
            format!("{manufacturer} {model}")
        };
        Self {
            source: Source::Serial(serial.to_owned()),
            name,
            release: trim_zeros(get(&["ro.build.version.release"], "")),
            api: trim_zeros(get(&["ro.build.version.sdk_full", "ro.build.version.sdk"], "")),
            online: true,
        }
    }

    /// 设备的序列号，文件没有。
    pub fn serial(&self) -> Option<&str> {
        match &self.source {
            Source::Serial(serial) => Some(serial),
            Source::File(_) => None,
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match &self.source {
            Source::Serial(_) => None,
            Source::File(file) => Some(file),
        }
    }

    pub fn is_file(&self) -> bool {
        self.file().is_some()
    }

    pub fn is_emulator(&self) -> bool {
        self.serial().is_some_and(|serial| serial.starts_with("emulator-"))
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
        if self.is_file() { String::new() } else { format!(" Android {}, API {}", self.release, self.api) }
    }

    pub fn offline_mark(&self) -> &'static str {
        if self.online { "" } else { " [OFFLINE]" }
    }
}

fn trim_zeros(version: &str) -> String {
    let mut version = version;
    while let Some(shorter) = version.strip_suffix(".0") {
        version = shorter;
    }
    version.to_owned()
}
