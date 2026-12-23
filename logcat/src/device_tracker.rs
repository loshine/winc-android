//! 追踪设备的连接与断开。

use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Read};
use std::time::Duration;

use crate::adb::Adb;
use crate::device::Device;
use crate::util::spawn;

const RETRY: Duration = Duration::from_secs(2);

pub struct DeviceTracker<F> {
    adb: Adb,
    on_change: F,
    online: BTreeSet<String>,
}

pub enum Change {
    Online(Device),
    /// 断开的设备的序列号。
    Offline(String),
}

impl<F: FnMut(Change) + Send + 'static> DeviceTracker<F> {
    pub fn start(adb: Adb, on_change: F) {
        let mut tracker = Self { adb, on_change, online: BTreeSet::new() };
        spawn("devices", move || {
            loop {
                if let Err(e) = tracker.track() {
                    crate::log::warn("Device tracking stopped", e);
                }
                tracker.update("");
                std::thread::sleep(RETRY);
            }
        });
    }

    /// 每次变化时 adb 输出四位十六进制长度和完整的设备列表。
    fn track(&mut self) -> io::Result<()> {
        let running = self.adb.start(&["track-devices"])?;
        let mut input = BufReader::new(&running.output);
        loop {
            let mut length = [0; 4];
            input.read_exact(&mut length)?;
            // 服务尚未启动时，长度之前会有以 * 开头的提示行。
            while length[0] == b'*' {
                input.skip_until(b'\n')?;
                input.read_exact(&mut length)?;
            }
            let length = std::str::from_utf8(&length).ok().and_then(|text| usize::from_str_radix(text, 16).ok());
            let mut list = vec![0; length.ok_or_else(|| io::Error::other("invalid length"))?];
            input.read_exact(&mut list)?;
            self.update(&String::from_utf8_lossy(&list));
        }
    }

    fn update(&mut self, list: &str) {
        let mut now = BTreeSet::new();
        for line in list.lines() {
            let mut parts = line.split_whitespace();
            if let (Some(serial), Some("device")) = (parts.next(), parts.next()) {
                now.insert(serial.to_owned());
            }
        }
        for serial in self.online.extract_if(.., |serial| !now.contains(serial)) {
            (self.on_change)(Change::Offline(serial));
        }
        for serial in now {
            if self.online.contains(&serial) {
                continue;
            }
            match self.adb.run(Duration::from_secs(5), &["-s", &serial, "shell", "getprop"]) {
                Ok(properties) => {
                    (self.on_change)(Change::Online(Device::of_properties(&serial, &properties)));
                    self.online.insert(serial);
                }
                Err(e) => crate::log::warn(format_args!("Failed to query {serial}"), e),
            }
        }
    }
}
