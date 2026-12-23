//! 日志文件的读写。支持的格式同 Android Studio：`.logcat`、threadtime、bugreport 与 Firebase。

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;

use chrono::{DateTime, Datelike, Local};
use regex::Regex;

use crate::device::Device;
use crate::json::{self, Value};
use crate::logcat::message::{LogLevel, Message, Names, Proc};
use crate::logcat::time;
use crate::logcat::zip;
use crate::util::regex;

/// 可以打开的文件的扩展名。
pub const EXTENSIONS: &[&str] = &[".logcat", ".txt", ".zip"];

/// 读出的内容。
pub struct Content {
    pub messages: Vec<Arc<Message>>,
    /// 保存时的过滤条件与项目的包名，仅 `.logcat` 文件有。
    filter: Option<String>,
    application_ids: BTreeSet<String>,
}

impl Content {
    fn of_messages(messages: Vec<Arc<Message>>) -> Self {
        Self { messages, filter: None, application_ids: BTreeSet::new() }
    }

    /// 过滤条件中的 `package:mine` 指保存时的项目，换成那时的包名。
    pub fn filter_for(&self, current: &BTreeSet<String>) -> Option<String> {
        const MINE: &str = "package:mine";
        let filter = self.filter.as_ref()?;
        if !filter.contains(MINE) || (!self.application_ids.is_empty() && self.application_ids == *current) {
            return Some(filter.clone());
        }
        let terms: Vec<_> = self.application_ids.iter().map(|id| format!("package:{id}")).collect();
        Some(match terms.as_slice() {
            [] => filter.replace(MINE, ""),
            [term] => filter.replace(MINE, term),
            _ if filter == MINE => terms.join(" "),
            _ => filter.replace(MINE, &format!("({})", terms.join(" | "))),
        })
    }
}

const SYSTEM_LOG: &str = "--------- beginning of ";
const BUGREPORT_START: &str = "------ SYSTEM LOG ";
const BUGREPORT_END: &str = " was the duration of 'SYSTEM LOG' ------";

macro_rules! time_pattern {
    () => {
        r"^(?<month>[0-9]{2})-(?<day>[0-9]{2}) (?<hour>[0-9]{2}):(?<minute>[0-9]{2}):(?<second>[0-9]{2})\.(?<millis>[0-9]{3})"
    };
}
macro_rules! thread_pattern {
    () => {
        r" +(?<pid>[0-9]+) +(?<tid>[0-9]+) (?<level>[VDIWEAF]) (?<tag>.+?): (?<message>.*)$"
    };
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    ThreadTime,
    Bugreport,
    Firebase,
}

impl Kind {
    fn pattern(self) -> &'static Regex {
        match self {
            Self::ThreadTime => regex!(concat!(time_pattern!(), thread_pattern!())),
            Self::Bugreport => regex!(concat!(time_pattern!(), " +[0-9A-Za-z_]+", thread_pattern!())),
            Self::Firebase => regex!(concat!(time_pattern!(), r": (?<level>[VDIWEAF])/(?<tag>.+?)\((?<pid>[0-9]+)\): (?<message>.*)$")),
        }
    }
}

pub fn read(file: &Path) -> io::Result<Content> {
    let created = fs::metadata(file).and_then(|data| data.created().or_else(|_| data.modified()))?;
    let year = DateTime::<Local>::from(created).year();
    if file.to_string_lossy().ends_with(".zip") {
        let is_report = |name: &str| name.starts_with("bugreport-") && name.ends_with(".txt");
        let text =
            zip::read_entry(file, is_report)?.ok_or_else(|| io::Error::other(format!("Bugreport not found in {}", file.display())))?;
        return parse(text.as_slice(), Kind::Bugreport, year, file).map(Content::of_messages);
    }
    let mut first = String::new();
    for line in lines(BufReader::new(File::open(file)?)).take(10) {
        let line = line?;
        if !line.starts_with(SYSTEM_LOG) {
            first = line;
            break;
        }
    }
    if first.starts_with('{') {
        return read_json(&fs::read_to_string(file)?);
    }
    let kind = if Kind::ThreadTime.pattern().is_match(&first) {
        Kind::ThreadTime
    } else if first == "=".repeat(56) {
        Kind::Bugreport
    } else if Kind::Firebase.pattern().is_match(&first) {
        Kind::Firebase
    } else {
        return Err(io::Error::other(format!("File '{}' is not a valid Logcat file", file.display())));
    };
    parse(BufReader::new(File::open(file)?), kind, year, file).map(Content::of_messages)
}

/// 日志里可能有无效的 UTF-8 字节，替换而不是报错。
fn lines(input: impl BufRead) -> impl Iterator<Item = io::Result<String>> {
    input.split(b'\n').map(|line| line.map(|line| String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(&line)).into_owned()))
}

/// 逐行解析，头部完全相同的相邻各行合并为一条消息。
fn parse(input: impl BufRead, kind: Kind, year: i32, file: &Path) -> io::Result<Vec<Arc<Message>>> {
    let bugreport = kind == Kind::Bugreport;
    let mut out = Vec::new();
    let mut processes: HashMap<i32, Arc<Proc>> = HashMap::new();
    let mut last: Option<Message> = None;
    let mut in_log = !bugreport;
    let mut found = in_log;
    for (index, line) in lines(input).enumerate() {
        let line = line?;
        if !in_log {
            in_log = line.starts_with(BUGREPORT_START);
            found |= in_log;
        } else if bugreport && line.ends_with(BUGREPORT_END) {
            // 生成报告期间的日志由第二条 logcat 命令输出，在后面另成一段。
            in_log = false;
        } else if line.starts_with(SYSTEM_LOG) {
            out.extend(last.take().map(Arc::new));
            out.push(Message::system(line));
        } else {
            let next = parse_line(&line, kind, year, &mut processes).ok_or_else(|| {
                io::Error::other(format!("Error parsing [{}:{}]. Invalid logcat line: {line}", file.display(), index + 1))
            })?;
            let header = |m: &Message| (m.level, m.pid, m.tid, m.timestamp);
            match &mut last {
                Some(last) if header(last) == header(&next) && last.tag == next.tag => {
                    last.text.push('\n');
                    last.text.push_str(&next.text);
                }
                _ => out.extend(last.replace(next).map(Arc::new)),
            }
        }
    }
    if !found {
        return Err(io::Error::other("SYSTEM LOG not found"));
    }
    out.extend(last.map(Arc::new));
    Ok(out)
}

fn parse_line(line: &str, kind: Kind, year: i32, processes: &mut HashMap<i32, Arc<Proc>>) -> Option<Message> {
    let found = kind.pattern().captures(line)?;
    let pid = found["pid"].parse().ok()?;
    Some(Message {
        level: Some(LogLevel::by_letter(&found["level"])),
        pid,
        tid: if kind == Kind::Firebase { 0 } else { found["tid"].parse().ok()? },
        proc: processes.entry(pid).or_insert_with(|| Proc::unknown(pid)).clone(),
        tag: found["tag"].trim().to_owned(),
        timestamp: time::timestamp(year, &found)?,
        text: found["message"].to_owned(),
    })
}

fn read_json(text: &str) -> io::Result<Content> {
    let root = json::parse(text).map_err(io::Error::other)?;
    let metadata = root.get("metadata");
    let mut processes: HashMap<(i32, &str, &str), Arc<Proc>> = HashMap::new();
    let mut messages = Vec::new();
    for message in root.get("logcatMessages").items() {
        let header = message.get("header");
        let time = header.get("timestamp");
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let number = |value: &Value| value.as_i64().unwrap_or(0);
        let pid = number(header.get("pid")) as i32;
        let tag = text(header.get("tag"));
        let timestamp = number(time.get("seconds")).saturating_mul(1000).saturating_add(number(time.get("nanos")) / 1_000_000);
        let body = text(message.get("message"));
        if timestamp == 0 && pid == 0 && tag.is_empty() {
            messages.push(Message::system(body));
            continue;
        }
        let app = header.get("applicationId").as_str().unwrap_or_default();
        let process = header.get("processName").as_str().unwrap_or_default();
        let proc = processes
            .entry((pid, app, process))
            .or_insert_with(|| Proc::new(pid, Names { application_id: app.into(), process_name: process.into(), resolved: true }))
            .clone();
        let level = LogLevel::by_name(&text(header.get("logLevel")).to_lowercase()).unwrap_or(LogLevel::Info);
        messages.push(Arc::new(Message {
            level: Some(level),
            pid,
            tid: number(header.get("tid")) as i32,
            proc,
            tag,
            timestamp,
            text: body,
        }));
    }
    Ok(Content {
        messages,
        filter: metadata.get("filter").as_str().map(str::to_owned),
        application_ids: metadata.get("projectApplicationIds").strings().collect(),
    })
}

pub fn write(file: &Path, messages: &[Arc<Message>], device: &Device, filter: &str, application_ids: &BTreeSet<String>) -> io::Result<()> {
    let kind = if device.is_emulator() { "emulatorDevice" } else { "physicalDevice" };
    let root = Value::object([
        (
            "metadata",
            Value::object([
                ("device", Value::object([(kind, device_json(device))])),
                ("filter", filter.into()),
                ("projectApplicationIds", application_ids.iter().collect()),
            ]),
        ),
        ("logcatMessages", Value::Array(messages.iter().map(|message| message_json(message)).collect())),
    ]);
    fs::write(file, root.to_string())
}

fn device_json(device: &Device) -> Value {
    let serial = device.serial().unwrap_or_default();
    let minor = device.api.split('.').nth(1).and_then(|minor| minor.parse::<u16>().ok()).unwrap_or(0);
    let mut entries = vec![
        ("deviceId", Value::object([("pluginId", "".into()), ("isTemplate", false.into()), ("identifier", serial.into())])),
        ("serialNumber", serial.into()),
        ("isOnline", device.online.into()),
        ("release", (&device.release).into()),
        ("apiLevel", Value::object([("majorVersion", device.sdk().into()), ("minorVersion", i32::from(minor).into())])),
        ("featureLevel", device.sdk().into()),
    ];
    if device.is_emulator() {
        entries.extend([("avdName", (&device.name).into()), ("avdPath", "".into())]);
    } else {
        entries.extend([("manufacturer", "".into()), ("model", (&device.name).into())]);
    }
    entries.push(("type", "HANDHELD".into()));
    Value::Object(entries.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
}

fn message_json(message: &Message) -> Value {
    let names = message.proc.names();
    let time = Value::object([
        ("seconds", message.timestamp.div_euclid(1000).into()),
        ("nanos", (message.timestamp.rem_euclid(1000) * 1_000_000).into()),
    ]);
    let header = Value::object([
        ("logLevel", message.level.unwrap_or(LogLevel::Info).name().into()),
        ("pid", message.pid.into()),
        ("tid", message.tid.into()),
        ("applicationId", (&*names.application_id).into()),
        ("processName", (&*names.process_name).into()),
        ("tag", (&message.tag).into()),
        ("timestamp", time),
    ]);
    Value::object([("header", header), ("message", (&message.text).into())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logcat::message::fixtures::texts;

    #[test]
    fn reads_what_it_writes() {
        let folder = std::env::temp_dir().join(format!("logcat-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.txt");
        let lines = [
            "--------- beginning of main",
            "12-23 10:00:00.100  1000  1001 E Tag: one",
            "12-23 10:00:00.100  1000  1001 E Tag: two",
            "12-23 10:00:00.200  1000  1001 I Tag: 三",
        ];
        fs::write(&file, lines.join("\n") + "\n").unwrap();
        let text = read(&file).unwrap();
        assert_eq!(texts(&text.messages), ["--------- beginning of main", "one\ntwo", "三"]);

        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<BTreeSet<_>>();
        let device = Device::of_properties("S1", "[ro.build.version.release]: [17]\n[ro.build.version.sdk]: [37]");
        let saved = folder.join("a.logcat");
        write(&saved, &text.messages, &device, "package:mine tag:a", &ids(&["a.b", "a.c"])).unwrap();
        let content = read(&saved).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(texts(&content.messages), texts(&text.messages));
        assert_eq!((content.messages[2].timestamp, content.messages[2].tag.as_str()), (text.messages[2].timestamp, "Tag"));
        assert_eq!(content.filter_for(&ids(&["x.y"])).unwrap(), "(package:a.b | package:a.c) tag:a");
        assert_eq!(content.filter_for(&ids(&["a.b", "a.c"])).unwrap(), "package:mine tag:a");
    }
}
