//! 应用运行到的设备。

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use crate::adb::{self, Adb};
use crate::context::Context;
use crate::device::{AVD_PREFIX, Device, avd_title, is_local_emulator};
use crate::device_list::{READY, distinct, explain, is_listed, running, serials, states};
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
    /// 安装到哪个用户，之后的操作也只针对它，不影响工作资料等。系统不区分用户时为空。
    pub user: Option<u32>,
}

/// 已连接的设备，不启动模拟器。`id` 见 [`Device::id`]，`user` 为空时是当前用户。
pub fn connected(adb: &Adb, id: &str, user: Option<u32>) -> Result<ReadyDevice, String> {
    let serial = match id.strip_prefix(AVD_PREFIX) {
        Some(avd) => running(adb, avd).ok_or_else(|| format!("{} is not running.", avd_title(avd)))?,
        None => serials(adb)?.into_iter().find(|serial| serial == id).ok_or_else(|| format!("{id} is not connected."))?,
    };
    ReadyDevice::query(adb, serial, user)
}

impl ReadyDevice {
    fn query(adb: &Adb, serial: String, user: Option<u32>) -> Result<Self, String> {
        let device = Device::query(adb, &serial, TIMEOUT).map_err(|e| format!("{serial} is not available - {e}"))?;
        let id = device.id().unwrap_or_default();
        let mut ready = Self { id, sdk: device.sdk(), name: device.name, abis: device.abis, user: None, serial };
        if ready.sdk >= NOUGAT {
            // 记住具体的用户，之后切换用户也不受影响。
            ready.user = Some(user.map_or_else(|| ready.current_user(adb), Ok)?);
        }
        Ok(ready)
    }

    fn current_user(&self, adb: &Adb) -> Result<u32, String> {
        let failed = |e: String| format!("The current user of {} is unknown - {e}", self.name);
        let output = self.shell(adb, "am get-current-user").map_err(|e| failed(e.to_string()))?;
        output.trim().parse().map_err(|_| failed(output.trim().to_owned()))
    }

    /// 由设备的 shell 执行。
    pub fn shell(&self, adb: &Adb, command: &str) -> Result<String, adb::Error> {
        adb.run(COMMAND_TIMEOUT, &["-s", &self.serial, "shell", command])
    }

    /// 指定 [`Self::user`] 的参数，前面有空格，用于 [`Self::shell`] 执行的命令。
    pub fn shell_user(&self) -> String {
        self.user.map(|user| format!(" --user {user}")).unwrap_or_default()
    }

    /// 卸载应用，连同数据一起删除，失败时返回原因。`everyone` 表示为所有用户卸载，否则只为 [`Self::user`]。
    pub fn uninstall(&self, adb: &Adb, id: &str, everyone: bool) -> Result<(), String> {
        let mut args = vec!["-s", &self.serial, "uninstall"];
        let user = self.user.filter(|_| !everyone).map(|user| user.to_string());
        if let Some(user) = &user {
            args.extend(["--user", user]);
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
        let (connected, others): (Vec<_>, Vec<_>) = states(adb)?.into_iter().partition(|(_, state)| state == READY);
        let connected: Vec<_> = connected.into_iter().map(|(serial, _)| serial).collect();
        if id != ALL {
            return Self::one(context, adb, id, connected, others).map(|target| vec![target]);
        }
        if connected.is_empty() {
            let reasons: String = others.iter().map(|(serial, state)| format!("\n  {}", explain(serial, state))).collect();
            return Err(format!("No connected devices. Connect a device or start an emulator. {SELECT}{reasons}"));
        }
        for (serial, state) in &others {
            say(&format!("Skipping a device: {}", explain(serial, state)));
        }
        Ok(distinct(adb, connected).into_iter().map(Self::Serial).collect())
    }

    /// `others` 是还不能使用的设备与它们的状态。
    fn one(context: &Context, adb: &Adb, id: &str, connected: Vec<String>, others: Vec<(String, String)>) -> Result<Self, String> {
        if let Some(avd) = id.strip_prefix(AVD_PREFIX) {
            return match running(adb, avd) {
                Some(serial) => Ok(Self::Serial(serial)),
                None => Self::start(context, avd),
            };
        }
        if !id.is_empty() {
            if connected.iter().any(|serial| serial == id) {
                return Ok(Self::Serial(id.to_owned()));
            }
            let other = others.iter().find(|(serial, _)| serial == id);
            return Err(other.map_or_else(
                || format!("{id} is not connected. Connect it or select another device."),
                |(serial, state)| explain(serial, state),
            ));
        }
        let connected = if connected.len() > 1 { distinct(adb, connected) } else { connected };
        if connected.is_empty() {
            // 模拟器可能正在启动，不能再启动一次。
            let mut starting = others.iter().filter(|(serial, _)| is_local_emulator(serial));
            if let (Some((serial, _)), None) = (starting.next(), starting.next()) {
                return Ok(Self::Serial(serial.clone()));
            }
            // 插上了手机时用户想用的是它，断开的网络设备则常常残留在列表中。
            if let Some((serial, state)) = others.iter().find(|(_, state)| state != "offline") {
                return Err(explain(serial, state));
            }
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

    /// 等待系统启动完成。`user` 是要安装到的用户，为空时是当前用户。
    pub fn wait(self, adb: &Adb, user: Option<u32>) -> Result<ReadyDevice, String> {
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
                Err(_) if is_local_emulator(&serial) && is_listed(adb, &serial) => {}
                Err(e) => return Err(format!("{serial} is not available - {e}")),
            }
            if !waiting {
                say(&format!("Waiting for {serial} to start"));
                waiting = true;
            }
            std::thread::sleep(INTERVAL);
        }
        ReadyDevice::query(adb, serial, user)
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
