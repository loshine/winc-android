//! 日志消息、级别与进程。

use std::fmt;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::Instant;

use chrono::{Local, TimeZone};

/// 日志级别，名称与字母同 Android Studio。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum LogLevel {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Assert,
}

impl LogLevel {
    pub const ALL: [Self; 6] = [Self::Verbose, Self::Debug, Self::Info, Self::Warn, Self::Error, Self::Assert];

    pub fn name(self) -> &'static str {
        ["VERBOSE", "DEBUG", "INFO", "WARN", "ERROR", "ASSERT"][self as usize]
    }

    /// 过滤语法中的小写名称，如 `warn`。
    pub fn filter_name(self) -> &'static str {
        ["verbose", "debug", "info", "warn", "error", "assert"][self as usize]
    }

    pub fn letter(self) -> char {
        ['V', 'D', 'I', 'W', 'E', 'A'][self as usize]
    }

    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.filter_name() == name)
    }

    pub fn by_letter(letter: &str) -> Self {
        match letter {
            "V" => Self::Verbose,
            "D" => Self::Debug,
            "I" => Self::Info,
            "E" => Self::Error,
            "F" | "A" => Self::Assert,
            _ => Self::Warn,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// 一个进程的名称。
///
/// 新进程的首批日志往往早于进程名可查的时刻，因此同一进程的消息共享一个可变对象：名称查到后，
/// 已收到的消息随之更新，不会一直显示为 `pid-N`。
pub struct Proc {
    pub pid: i32,
    pub created_at: Instant,
    names: RwLock<Names>,
}

#[derive(Clone)]
pub struct Names {
    pub application_id: Arc<str>,
    pub process_name: Arc<str>,
    pub resolved: bool,
}

impl Names {
    /// 进程名中冒号之前的部分是应用包名。
    pub fn of_process(name: &str, resolved: bool) -> Self {
        let application_id = name.split(':').next().unwrap_or_default();
        Self { application_id: application_id.into(), process_name: name.into(), resolved }
    }

    pub fn app_name(&self) -> &Arc<str> {
        if self.application_id.is_empty() { &self.process_name } else { &self.application_id }
    }
}

impl Proc {
    pub fn new(pid: i32, names: Names) -> Arc<Self> {
        Arc::new(Self { pid, created_at: Instant::now(), names: RwLock::new(names) })
    }

    pub fn unknown(pid: i32) -> Arc<Self> {
        let name: Arc<str> = format!("pid-{pid}").into();
        Self::new(pid, Names { application_id: name.clone(), process_name: name, resolved: false })
    }

    pub fn names(&self) -> Names {
        self.names.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn rename(&self, names: Names) {
        *self.names.write().unwrap_or_else(|e| e.into_inner()) = names;
    }
}

/// 一条日志。`level` 为 `None` 的是系统消息，如进程开始与结束的提示，没有头部，也不受过滤影响。
pub struct Message {
    pub level: Option<LogLevel>,
    pub pid: i32,
    pub tid: i32,
    pub proc: Arc<Proc>,
    pub tag: String,
    /// 自纪元起的毫秒数。
    pub timestamp: i64,
    pub text: String,
}

impl Message {
    pub fn system(text: impl Into<String>) -> Arc<Self> {
        static NO_PROC: LazyLock<Arc<Proc>> = LazyLock::new(|| Proc::new(0, Names::of_process("", true)));
        Arc::new(Self { level: None, pid: 0, tid: 0, proc: NO_PROC.clone(), tag: String::new(), timestamp: 0, text: text.into() })
    }

    pub fn is_system(&self) -> bool {
        self.level.is_none()
    }

    /// 本地时区的时间，如 `2026-01-02 03:04:05.678`。
    pub fn date_time(&self) -> String {
        match Local.timestamp_millis_opt(self.timestamp).earliest() {
            Some(time) => time.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            None => String::from("0000-00-00 00:00:00.000"),
        }
    }

    /// 未指定字段的过滤词所匹配的整行文字。
    pub fn line(&self) -> String {
        let letter = self.level.map_or(' ', LogLevel::letter);
        format!("{} {}-{} {} {} {letter}: {}", self.date_time(), self.pid, self.tid, self.tag, self.proc.names().application_id, self.text)
    }
}

/// 测试用的消息。
#[cfg(test)]
pub mod fixtures {
    use super::*;

    pub const NOW: i64 = 1_000_000_000_000;

    pub fn proc(pid: i32, app: &str) -> Arc<Proc> {
        Proc::new(pid, Names { application_id: app.into(), process_name: app.into(), resolved: true })
    }

    pub fn message(level: LogLevel, tag: &str, app: &str, text: &str) -> Message {
        Message { level: Some(level), pid: 1, tid: 2, proc: proc(1, app), tag: tag.into(), timestamp: NOW, text: text.into() }
    }

    pub fn texts(messages: &[Arc<Message>]) -> Vec<&str> {
        messages.iter().map(|message| message.text.as_str()).collect()
    }
}
