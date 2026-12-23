//! 应用运行到的设备。

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use crate::adb::{self, Adb};
use crate::context::Context;
use crate::device::{AVD_PREFIX, Device, avd_title};
use crate::device_list::{is_listed, running, serials};
use crate::emulator;

use super::say;

/// 提示用户选择设备，名称与工具栏按钮一致。
const SELECT: &str = "Use the “Select Device” button to choose one.";
/// 代替设备，表示所有已连接的设备。与 plugin.json 中的选项一致，会显示在对话框中。
pub const ALL: &str = "ALL";
const TIMEOUT: Duration = Duration::from_secs(10);
/// 在设备上执行的操作可能较慢，如启动与卸载应用。
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(1);
/// 从这个版本起可以指定用户，并能查询可以启动的界面。
pub const NOUGAT: i32 = 24;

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
        let device = Device::query(adb, &serial, TIMEOUT).map_err(|e| format!("{serial} is not available - {e}"))?;
        Ok(Self { id: device.id().unwrap_or_default(), sdk: device.sdk(), name: device.name, abis: device.abis, serial })
    }

    /// 由设备的 shell 执行。
    pub fn shell(&self, adb: &Adb, command: &str) -> Result<String, adb::Error> {
        adb.run(COMMAND_TIMEOUT, &["-s", &self.serial, "shell", command])
    }

    /// `adb install` 与 `adb uninstall` 的参数，只针对当前用户，不影响工作资料等。更旧的系统不区分。
    pub fn user_args(&self) -> &'static [&'static str] {
        if self.sdk >= NOUGAT { &["--user", "current"] } else { &[] }
    }

    /// 同 [`Self::user_args`]，用于 [`Self::shell`] 执行的命令。较旧的 `pm` 只接受数字，不接受 `current`。
    pub fn shell_user(&self) -> &'static str {
        if self.sdk >= NOUGAT { " --user $(am get-current-user)" } else { "" }
    }

    /// 卸载应用，连同数据一起删除，失败时返回原因。`everyone` 表示为所有用户卸载，否则只为当前用户。
    pub fn uninstall(&self, adb: &Adb, id: &str, everyone: bool) -> Result<(), String> {
        let mut args = vec!["-s", &self.serial, "uninstall"];
        if !everyone {
            args.extend(self.user_args());
        }
        args.push(id);
        let output = adb.run(COMMAND_TIMEOUT, &args).map_err(|e| e.to_string())?;
        // 旧版本的 adb 失败时退出码也为 0。
        if output.contains("Success") { Ok(()) } else { Err(output.trim().to_owned()) }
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
        // 不再等待时接收方已经离开。
        let on_exit = move |reason| drop(sender.send(reason));
        emulator.start(avd, on_exit).map_err(|e| failed(avd, Some(e.to_string())))?;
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
                Err(_) if serial.starts_with("emulator-") && is_listed(adb, &serial) => {}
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

fn failed(avd: &str, reason: Option<String>) -> String {
    format!("{} did not start - {}", avd_title(avd), reason.as_deref().unwrap_or("the emulator was closed"))
}
