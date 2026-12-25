//! 运行 `logcat -v long` 并把输出组装成消息。

use std::io::{self, BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Datelike;

use crate::adb::{Adb, Stopper};
use crate::logcat::message::{LogLevel, Message, Proc};
use crate::logcat::process_monitor::ProcessMonitor;
use crate::logcat::stack_traces;
use crate::logcat::time;
use crate::util::{regex, spawn};

const MAX_BATCH: usize = 1000;
const MAX_QUEUED: usize = 20;
/// 这么久没有新输出时，把最后一条消息视为结束。
const IDLE: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Shared {
    stopped: AtomicBool,
    process: Mutex<Option<Stopper>>,
}

impl Shared {
    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

pub struct LogcatReader {
    shared: Arc<Shared>,
}

impl LogcatReader {
    /// `sdk` 是设备的 API 级别。
    pub fn start(
        adb: Adb,
        serial: String,
        sdk: i32,
        processes: ProcessMonitor,
        mut on_messages: impl FnMut(Vec<Arc<Message>>) + Send + 'static,
    ) -> Self {
        let shared: Arc<Shared> = Arc::default();
        // 读取线程结束时通道随之关闭，组装线程据此得知 logcat 已退出。
        let (sender, receiver) = mpsc::sync_channel(MAX_QUEUED);
        // 从 Android 7 起可以输出自纪元起的秒数，不受设备时区影响。
        let epoch = sdk >= 24;
        let monitor = processes.clone();
        let reader = shared.clone();
        spawn("logcat", move || {
            monitor.wait_first();
            if let Err(e) = read(&adb, &serial, epoch, &reader, &sender)
                && !reader.is_stopped()
            {
                crate::log::warn("Logcat stopped", e);
            }
        });
        let assembler = shared.clone();
        let monitor = processes.clone();
        let on_messages = move |messages: Vec<Arc<Message>>| {
            messages.iter().for_each(|message| monitor.observe(message));
            on_messages(messages);
        };
        spawn("assembler", move || assemble(Assembler::new(epoch, move |pid| processes.get(pid)), &receiver, &assembler, on_messages));
        Self { shared }
    }

    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Release);
        if let Some(process) = self.shared.process.lock().unwrap_or_else(|e| e.into_inner()).take() {
            process.stop();
        }
    }
}

fn read(adb: &Adb, serial: &str, epoch: bool, shared: &Shared, sender: &SyncSender<Vec<String>>) -> io::Result<()> {
    let args = ["-s", serial, "logcat", "-v", "long", "-v", "epoch"];
    let mut running = adb.start(if epoch { &args } else { &args[..5] })?;
    running.input = None;
    *shared.process.lock().unwrap_or_else(|e| e.into_inner()) = Some(running.stopper());
    let mut input = BufReader::with_capacity(1 << 16, &running.output);
    let mut batch = Vec::new();
    let mut line = Vec::new();
    while !shared.is_stopped() && input.read_until(b'\n', &mut line)? > 0 {
        batch.push(String::from_utf8_lossy(line.strip_suffix(b"\n").unwrap_or(&line)).replace('\r', ""));
        line.clear();
        if batch.len() >= MAX_BATCH || !input.buffer().contains(&b'\n') {
            send(shared, sender, std::mem::take(&mut batch));
        }
    }
    Ok(())
}

/// 停止后组装线程不再取数据，不能无限期等待。
fn send(shared: &Shared, sender: &SyncSender<Vec<String>>, mut batch: Vec<String>) {
    while !shared.is_stopped() {
        match sender.try_send(batch) {
            Err(TrySendError::Full(rest)) => batch = rest,
            Ok(()) | Err(TrySendError::Disconnected(_)) => return,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn assemble(
    mut assembler: Assembler<impl Fn(i32) -> Arc<Proc>>,
    receiver: &Receiver<Vec<String>>,
    shared: &Shared,
    mut on_messages: impl FnMut(Vec<Arc<Message>>),
) {
    let mut open = true;
    while open && !shared.is_stopped() {
        let timeout = if assembler.has_pending() { IDLE } else { Duration::from_secs(1) };
        let messages = match receiver.recv_timeout(timeout) {
            Ok(lines) => assembler.add(lines),
            Err(RecvTimeoutError::Timeout) => assembler.flush().into_iter().collect(),
            Err(RecvTimeoutError::Disconnected) => {
                open = false;
                assembler.finish()
            }
        };
        if !messages.is_empty() && !shared.is_stopped() {
            on_messages(messages);
        }
    }
}

/// 由行组装消息。
///
/// 消息以空行结尾，但正文里也可以有空行，所以只有读到下一条的开头才能确定上一条已经结束。最后一条在一段时间
/// 没有新输出后视为结束。
pub struct Assembler<F> {
    epoch: bool,
    processes: F,
    /// 尚未结束的消息，正文在 `lines` 中。
    pending: Option<Message>,
    lines: Vec<String>,
}

impl<F: Fn(i32) -> Arc<Proc>> Assembler<F> {
    /// `processes` 返回进程号对应的进程。
    pub fn new(epoch: bool, processes: F) -> Self {
        Self { epoch, processes, pending: None, lines: Vec::new() }
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some() && !self.lines.is_empty()
    }

    pub fn add(&mut self, lines: impl IntoIterator<Item = String>) -> Vec<Arc<Message>> {
        let mut out = Vec::new();
        for line in lines {
            if line.starts_with("--------- beginning of ") {
                out.extend(self.flush());
                out.push(Message::system(line));
            } else if let Some(next) = self.parse_header(&line) {
                out.extend(self.flush());
                self.pending = Some(next);
            } else if self.pending.is_some() {
                self.lines.push(line);
            }
        }
        out
    }

    /// 取出尚未结束的消息。
    pub fn flush(&mut self) -> Option<Arc<Message>> {
        let lines = std::mem::take(&mut self.lines);
        let mut message = self.pending.take().filter(|_| !lines.is_empty())?;
        message.text = stack_traces::expand(&lines).join("\n");
        message.text.truncate(message.text.trim_end_matches('\n').len());
        Some(Arc::new(message))
    }

    /// logcat 已退出：最后一条消息之后若还有文字，是 logcat 的错误信息。
    pub fn finish(&mut self) -> Vec<Arc<Message>> {
        let mut error = String::new();
        if self.has_pending()
            && let Some(blank) = self.lines.iter().position(String::is_empty)
        {
            error = self.lines[blank + 1..].join("\n").trim().to_owned();
            if !error.is_empty() {
                self.lines.truncate(blank);
            }
        }
        let error = Some(error).filter(|error| !error.is_empty()).map(Message::system);
        self.flush().into_iter().chain(error).collect()
    }

    fn parse_header(&self, line: &str) -> Option<Message> {
        if !line.starts_with("[ ") {
            return None;
        }
        let found = if self.epoch {
            regex!(
                r"^\[ +(?<seconds>[0-9]+)\.(?<millis>[0-9]{3}) +(?<pid>[0-9]+): *(?<tid>[0-9A-Za-z_]+) +(?<level>[VDIWEAF])/(?<tag>.*?) +]$"
            )
        } else {
            regex!(concat!(
                r"^\[ +(?<month>[0-9]{2})-(?<day>[0-9]{2}) +(?<hour>[0-9]{2}):(?<minute>[0-9]{2}):(?<second>[0-9]{2})\.(?<millis>[0-9]{3})",
                r" +(?<pid>[0-9]+): *(?<tid>[0-9A-Za-z_]+) +(?<level>[VDIWEAF])/(?<tag>.*?) +]$"
            ))
        }
        .captures(line)?;
        let timestamp = if self.epoch {
            found["seconds"].parse::<i64>().ok()?.checked_mul(1000)? + found["millis"].parse::<i64>().ok()?
        } else {
            time::timestamp(chrono::Local::now().year(), &found)?
        };
        let pid = found["pid"].parse().ok()?;
        Some(Message {
            level: Some(LogLevel::by_letter(&found["level"])),
            pid,
            tid: parse_tid(&found["tid"]),
            proc: (self.processes)(pid),
            tag: found["tag"].to_owned(),
            timestamp,
            text: String::new(),
        })
    }
}

/// 有的版本以十六进制输出线程号。
fn parse_tid(text: &str) -> i32 {
    match text.strip_prefix("0x") {
        Some(hex) => i32::from_str_radix(hex, 16),
        None => text.parse(),
    }
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logcat::message::fixtures::{proc, texts};

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn assembles_messages() {
        let mut a = Assembler::new(true, |pid| proc(pid, &format!("app-{pid}")));
        assert!(a.add(lines(&["Lost", ""])).is_empty());
        let first = "[          1619900000.101  1: 2000 D/Tag  ]";
        let second = "[          1619900000.102  2: 0x1f I/Tag 2  ]";
        let third = "[          1619900000.103  1:2000 E/Tag3  ]";
        assert_eq!(texts(&a.add(lines(&[first, "Message 1", "", second, "Line 1", ""]))), ["Message 1"]);
        let more = a.add(lines(&["Line 3", "", "--------- beginning of crash", third, "Message 3", ""]));
        assert_eq!(texts(&more), ["Line 1\n\nLine 3", "--------- beginning of crash"]);
        assert_eq!((more[0].pid, more[0].tid, more[0].tag.as_str()), (2, 0x1f, "Tag 2"));
        let last = a.flush().unwrap();
        assert_eq!((last.level, last.pid, last.tid), (Some(LogLevel::Error), 1, 2000));
        assert_eq!((last.tag.as_str(), last.timestamp, last.text.as_str()), ("Tag3", 1_619_900_000_103, "Message 3"));
        assert_eq!(&*last.proc.names().application_id, "app-1");
        assert!(!a.has_pending());
        a.add(lines(&[third, "Message", "", "logcat: Unexpected EOF!"]));
        assert_eq!(texts(&a.finish()), ["Message", "logcat: Unexpected EOF!"]);
    }

    #[test]
    fn parses_old_headers() {
        let mut a = Assembler::new(false, |pid| proc(pid, "a"));
        a.add(lines(&["[ 12-23 10:00:00.100  1000: 1001 W/a / b ]", "text"]));
        let message = a.flush().unwrap();
        assert_eq!((message.pid, message.tid, message.tag.as_str()), (1000, 1001, "a / b"));
        assert!(message.date_time().ends_with("-12-23 10:00:00.100"));
    }
}
