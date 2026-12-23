//! 应用运行到的设备。

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use crate::adb::Adb;
use crate::context::Context;
use crate::device::{AVD_PREFIX, Device, avd_title};
use crate::device_list::{running, serials};
use crate::emulator;
use crate::util::data_folder;

use super::say;

/// 提示用户选择设备，名称与工具栏按钮一致。
const SELECT: &str = "Use the “Select Device” button to choose one.";
/// 代替设备，表示所有已连接的设备。与 plugin.json 中的选项一致，会显示在对话框中。
pub const ALL: &str = "ALL";
const TIMEOUT: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(1);

/// 已连接的设备，或正在启动的模拟器。
pub enum Target {
    Serial(String),
    Avd {
        name: String,
        /// 模拟器退出时收到原因，正常退出时为 `None`。
        exited: Receiver<Option<String>>,
    },
}

/// 可以安装应用的设备。
pub struct ReadyDevice {
    /// 见 [`Device::id`]。
    pub id: String,
    pub serial: String,
    pub name: String,
    pub sdk: i32,
    /// 支持的处理器架构，优先的在前。
    pub abis: Vec<String>,
}

/// 已连接的设备，不启动模拟器。`id` 见 [`Device::id`]。
pub fn connected(adb: &Adb, id: &str) -> Result<ReadyDevice, String> {
    let serial = match id.strip_prefix(AVD_PREFIX) {
        Some(avd) => running(adb, avd).ok_or_else(|| format!("{} is not running.", avd_title(avd)))?,
        None => serials(adb)?.into_iter().find(|serial| serial == id).ok_or_else(|| format!("{id} is not connected."))?,
    };
    ReadyDevice::query(adb, serial)
}

impl ReadyDevice {
    fn query(adb: &Adb, serial: String) -> Result<Self, String> {
        let failed = |e: crate::adb::Error| format!("{serial} is not available - {e}");
        let device = Device::query(adb, &serial, TIMEOUT).map_err(failed)?;
        // 较旧的系统只有后一个属性。
        let abis =
            adb.run(TIMEOUT, &["-s", &serial, "shell", "getprop ro.product.cpu.abilist; getprop ro.product.cpu.abi"]).map_err(failed)?;
        let abis = abis.split([',', '\n', '\r']).map(str::trim).filter(|abi| !abi.is_empty()).map(str::to_owned).collect();
        Ok(Self { id: device.id().unwrap_or_default(), name: device.name.clone(), sdk: device.sdk(), abis, serial })
    }
}

impl Target {
    /// `id` 见 [`Device::id`]，也可以是 [`ALL`]，为空时自动决定。未启动的模拟器在这里开始启动，不等待。
    pub fn prepare(context: &Context, adb: &Adb, id: &str) -> Result<Vec<Self>, String> {
        let connected = serials(adb)?;
        if id != ALL {
            return Self::one(context, adb, id, connected).map(|target| vec![target]);
        }
        if connected.is_empty() {
            return Err(format!("No connected devices. Connect a device or start an emulator. {SELECT}"));
        }
        Ok(connected.into_iter().map(Self::Serial).collect())
    }

    fn one(context: &Context, adb: &Adb, id: &str, connected: Vec<String>) -> Result<Self, String> {
        if let Some(avd) = id.strip_prefix(AVD_PREFIX) {
            return match running(adb, avd) {
                Some(serial) => Ok(Self::Serial(serial)),
                None => Self::start(context, avd),
            };
        }
        if !id.is_empty() {
            let found = connected.into_iter().find(|serial| serial == id);
            return found.map(Self::Serial).ok_or_else(|| format!("{id} is not connected. Connect it or select another device."));
        }
        match connected.as_slice() {
            [serial] => Ok(Self::Serial(serial.clone())),
            [] => match emulator::avds().as_slice() {
                [avd] if context.emulator.is_some() => Self::start(context, &avd.name),
                [] => Err(String::from("No connected devices. Connect a device or create an emulator.")),
                _ => Err(format!("No connected devices. {SELECT}")),
            },
            _ => Err(String::from("Several devices are connected. Use the “Select Device” button to choose one or all of them.")),
        }
    }

    fn start(context: &Context, avd: &str) -> Result<Self, String> {
        if !emulator::avds().iter().any(|other| other.name == avd) {
            return Err(format!("The emulator {} no longer exists. {SELECT}", avd_title(avd)));
        }
        let emulator = context.emulator.as_ref().ok_or("The Android Emulator is not installed.")?;
        say(&format!("Starting {}", avd_title(avd)));
        let (sender, exited) = channel();
        let log = data_folder().join("emulator").join(format!("{avd}.log"));
        // 不再等待时接收方已经离开。
        let on_exit = move |reason| drop(sender.send(reason));
        emulator.start(avd, log, on_exit).map_err(|e| failed(avd, Some(e.to_string())))?;
        Ok(Self::Avd { name: avd.to_owned(), exited })
    }

    /// 还不能查询设备时用来称呼它。
    pub fn title(&self) -> String {
        match self {
            Self::Serial(serial) => serial.clone(),
            Self::Avd { name, .. } => avd_title(name),
        }
    }

    /// 等待系统启动完成。
    pub fn wait(self, adb: &Adb) -> Result<ReadyDevice, String> {
        let serial = match &self {
            Self::Serial(serial) => serial.clone(),
            Self::Avd { name, .. } => {
                say(&format!("Waiting for {} to start", avd_title(name)));
                loop {
                    self.check()?;
                    if let Some(serial) = running(adb, name) {
                        break serial;
                    }
                    std::thread::sleep(INTERVAL);
                }
            }
        };
        let mut waiting = matches!(self, Self::Avd { .. });
        loop {
            self.check()?;
            // 安装需要的包管理服务在启动完成之前就可能有响应，两者都要确认。
            match adb.run(TIMEOUT, &["-s", &serial, "shell", "getprop sys.boot_completed; pm path android"]) {
                Ok(text) if text.starts_with('1') && text.contains("package:") => break,
                Ok(_) => {}
                // 启动中的模拟器还不接受命令。
                Err(_) if serial.starts_with("emulator-") && running_serial(adb, &serial) => {}
                Err(e) => return Err(format!("{serial} is not available - {e}")),
            }
            if !waiting {
                say(&format!("Waiting for {serial} to start"));
                waiting = true;
            }
            std::thread::sleep(INTERVAL);
        }
        ReadyDevice::query(adb, serial)
    }

    /// 启动的模拟器是否仍在运行。
    fn check(&self) -> Result<(), String> {
        let Self::Avd { name, exited } = self else { return Ok(()) };
        match exited.try_recv() {
            Err(TryRecvError::Empty) => Ok(()),
            Ok(reason) => Err(failed(name, reason)),
            Err(TryRecvError::Disconnected) => Err(failed(name, None)),
        }
    }
}

/// adb 是否仍列出这台设备，不论状态。
fn running_serial(adb: &Adb, serial: &str) -> bool {
    let list = adb.run(TIMEOUT, &["devices"]).unwrap_or_default();
    list.lines().any(|line| line.split('\t').next() == Some(serial))
}

fn failed(avd: &str, reason: Option<String>) -> String {
    format!("{} did not start - {}", avd_title(avd), reason.as_deref().unwrap_or("the emulator was closed"))
}
