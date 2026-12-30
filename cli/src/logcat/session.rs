//! 从一台设备读取日志，直到停止。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::adb::Adb;
use crate::device::Device;
use crate::logcat::app::{App, Poster};
use crate::logcat::logcat_reader::LogcatReader;
use crate::logcat::message::Message;
use crate::logcat::process_monitor::{Change, ProcessMonitor};
use crate::project::Project;

/// 界面来不及处理时读取线程等待，避免消息在内存中堆积。
const MAX_PENDING: usize = 20;

/// 丢弃时停止读取。
pub struct Session {
    processes: ProcessMonitor,
    reader: LogcatReader,
    stopped: Arc<AtomicBool>,
}

impl Session {
    /// `poster` 把收到的消息交给界面线程。
    pub fn start(adb: &Adb, device: &Device, project: Arc<Project>, poster: Poster) -> Option<Self> {
        let serial = device.serial()?.to_owned();
        let stopped: Arc<AtomicBool> = Arc::default();
        let is_stopped = stopped.clone();
        let post = move |action: Box<dyn FnOnce(&mut App) + Send>| {
            let stopped = is_stopped.clone();
            poster.post(move |app| {
                if !stopped.load(Ordering::Acquire) {
                    action(app);
                }
            });
        };
        let post_event = post.clone();
        let on_change = move |change| {
            let (event, pid, application_id) = match change {
                Change::Renamed => return post_event(Box::new(App::on_renamed)),
                Change::Started { pid, application_id } => ("STARTED", pid, application_id),
                Change::Ended { pid, application_id } => ("ENDED", pid, application_id),
            };
            if project.application_ids().contains(&*application_id) {
                let line = "-".repeat(28);
                let message = Message::system(format!("{line} PROCESS {event} ({pid}) for package {application_id} {line}"));
                post_event(Box::new(move |app| app.on_messages(vec![message])));
            }
        };
        let processes = ProcessMonitor::start(adb.clone(), serial.clone(), device.sdk(), on_change);
        // 每批消息占用一个位置，界面处理后（或丢弃时）归还。
        let (slot, slots) = mpsc::sync_channel::<()>(MAX_PENDING);
        let slots = Arc::new(std::sync::Mutex::new(slots));
        let on_messages = move |messages| {
            if slot.send(()).is_err() {
                return;
            }
            let release = Release(slots.clone());
            post(Box::new(move |app| {
                drop(release);
                app.on_messages(messages);
            }));
        };
        let reader = LogcatReader::start(adb.clone(), serial, device.sdk(), processes.clone(), on_messages);
        Some(Self { processes, reader, stopped })
    }
}

struct Release(Arc<std::sync::Mutex<mpsc::Receiver<()>>>);

impl Drop for Release {
    fn drop(&mut self) {
        let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).try_recv();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.processes.stop();
        self.reader.stop();
    }
}
