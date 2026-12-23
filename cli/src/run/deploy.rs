//! 把构建好的应用安装到各台设备并启动。

use std::sync::{Mutex, PoisonError};

use crate::adb::Adb;
use crate::gradle::{Built, Gradle};
use crate::logcat::Launched;

use super::apk::{self, Apk};
use super::launch::Launch;
use super::saved::Saved;
use super::target::{ReadyDevice, Target};
use super::{installer, say};

pub struct Deployment<'a> {
    pub adb: &'a Adb,
    pub gradle: &'a Gradle,
    pub built: &'a Built,
    /// 见 [`installer::install`]。
    pub install_flags: &'a str,
    pub launch: Launch<'a>,
}

/// 一台设备上的结果。
enum Outcome {
    /// 应用有可以启动的界面时为 `true`。
    Installed(Launched, bool),
    /// 需要先卸载已安装的应用，以及原因。
    Blocked(ReadyDevice, Apk, String),
}

impl Deployment<'_> {
    /// 同时安装到各台设备，返回已经启动的应用。有设备失败时，其余设备仍会完成。
    pub fn run(&self, targets: Vec<Target>) -> Result<Vec<Launched>, String> {
        let count = targets.len();
        let installed = Mutex::new(Vec::new());
        let outcomes: Vec<_> = std::thread::scope(|scope| {
            let installed = &installed;
            let threads: Vec<_> = targets.into_iter().map(|target| scope.spawn(move || self.deploy(target, installed))).collect();
            threads.into_iter().map(|thread| thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
        });
        let mut started = Vec::new();
        let mut failures = Vec::new();
        for (name, outcome) in outcomes {
            // 逐台询问，此时其他设备已经完成，不会有别的输出。
            let outcome = outcome.and_then(|outcome| match outcome {
                Outcome::Blocked(device, apk, reason) => {
                    installer::replace(self.adb, &device, &apk, self.install_flags, &reason)?;
                    self.start(&device, apk, &installed)
                }
                installed => Ok(installed),
            });
            match outcome {
                Ok(Outcome::Installed(app, true)) => started.push(app),
                Ok(_) => {}
                Err(e) => failures.push((name, e)),
            }
        }
        match failures.as_slice() {
            [] => Ok(started),
            [(_, e)] if count == 1 => Err(e.clone()),
            _ => {
                let list: String = failures.iter().map(|(name, e)| format!("\n  {name} - {e}")).collect();
                Err(format!("\nThe app was not started on {} of {count} devices:{list}", failures.len()))
            }
        }
    }

    /// 返回设备的名称与结果。
    fn deploy(&self, target: Target, installed: &Mutex<Vec<Launched>>) -> (String, Result<Outcome, String>) {
        let name = target.title();
        let device = match target.wait(self.adb) {
            Ok(device) => device,
            Err(e) => return (name, Err(e)),
        };
        (device.name.clone(), self.install(device, installed))
    }

    fn install(&self, device: ReadyDevice, installed: &Mutex<Vec<Launched>>) -> Result<Outcome, String> {
        let apk = apk::read(&self.built.folder, &device.abis)?;
        match installer::install(self.adb, &device, &apk, self.install_flags)? {
            Some(reason) => Ok(Outcome::Blocked(device, apk, reason)),
            None => self.start(&device, apk, installed),
        }
    }

    /// 启动刚刚安装的应用。启动失败时也记住它，仍然可以卸载。
    fn start(&self, device: &ReadyDevice, apk: Apk, installed: &Mutex<Vec<Launched>>) -> Result<Outcome, String> {
        let app = Launched { application_id: apk.application_id, device: device.id.clone() };
        {
            let mut installed = installed.lock().unwrap_or_else(PoisonError::into_inner);
            installed.push(app.clone());
            // 应用已经安装，仍然启动它。
            if let Err(e) = Saved::update(self.gradle, |saved| saved.last.clone_from(&installed)) {
                say(&format!(
                    "Failed to remember the installed app - {e}. Stop, Restart, Clear App Data and Uninstall still use the previous one."
                ));
            }
        }
        let started = self
            .launch
            .start(self.adb, device, &app.application_id, &self.built.namespace)
            .map_err(|e| format!("The app was installed but not started. {e}"))?;
        match &started {
            Some(started) => say(&format!("Started {started} on {}", device.name)),
            None => say(&format!("The app was installed on {}. It has no launcher activity to start.", device.name)),
        }
        Ok(Outcome::Installed(app, started.is_some()))
    }
}
