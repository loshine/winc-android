//! 日志各列的显示方式。默认值、列宽与截断规则同 Android Studio 的 Standard 与 Compact 视图。

use std::fmt::Write;

use crate::json::Value;
use crate::logcat::message::Message;

pub const MIN_WIDTH: usize = 10;
pub const MAX_WIDTH: usize = 200;

#[derive(Clone, PartialEq, Debug)]
pub struct Format {
    pub timestamp: bool,
    pub date: bool,
    pub pid: bool,
    pub tid: bool,
    pub tag: bool,
    pub tag_repeated: bool,
    pub tag_color: bool,
    pub tag_width: usize,
    pub app: bool,
    pub app_repeated: bool,
    pub app_width: usize,
    pub process: bool,
    pub process_repeated: bool,
    pub process_width: usize,
    pub level: bool,
}

/// 头部中的一列，范围为字节。
#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub start: usize,
    /// 文字的末尾，其后是用来对齐的空格。
    pub text_end: usize,
    pub end: usize,
    /// 文字过长，只显示了一部分。
    pub cut: bool,
}

/// 正文之前的文字，以及其中可以单独着色或单击的列。
#[derive(Default, Debug)]
pub struct Header {
    pub text: String,
    pub tag: Option<Column>,
    pub tag_color: bool,
    pub app: Option<Column>,
    /// 级别标记的位置，占三列。
    pub level: Option<usize>,
}

impl Format {
    pub fn standard() -> Self {
        Self {
            timestamp: true,
            date: true,
            pid: true,
            tid: true,
            tag: true,
            tag_repeated: true,
            tag_color: true,
            tag_width: 23,
            app: true,
            app_repeated: true,
            app_width: 35,
            process: false,
            process_repeated: true,
            process_width: 35,
            level: true,
        }
    }

    pub fn compact() -> Self {
        Self { date: false, pid: false, tag: false, app: false, ..Self::standard() }
    }

    /// 正文之前的总宽度。
    pub fn header_width(&self) -> usize {
        let column = |shown, width| if shown { width } else { 0 };
        column(self.timestamp, if self.date { 24 } else { 13 })
            + column(self.pid, if self.tid { 12 } else { 6 })
            + column(self.tag, self.tag_width + 1)
            + column(self.app, self.app_width + 1)
            + column(self.process, self.process_width + 1)
            + column(self.level, 4)
    }

    /// 返回正文之前的文字。`previous` 是上一条非系统消息。
    pub fn header(&self, message: &Message, previous: Option<&Message>) -> Header {
        let mut text = String::with_capacity(self.header_width());
        let mut header = Header { tag_color: self.tag_color, ..Header::default() };
        if self.timestamp {
            let time = message.date_time();
            text.push_str(if self.date { &time } else { time.split_once(' ').map_or("", |(_, time)| time) });
            text.push(' ');
        }
        if self.pid {
            let _ = if self.tid { write!(text, "{:>5}-{:<5} ", message.pid, message.tid) } else { write!(text, "{:<5} ", message.pid) };
        }
        if self.tag {
            let hidden = !self.tag_repeated && previous.is_some_and(|previous| previous.tag == message.tag);
            let tag = if hidden {
                ""
            } else if message.tag.is_empty() {
                "<no-tag>"
            } else {
                &message.tag
            };
            header.tag = Some(column(&mut text, tag, self.tag_width, (self.tag_width - 3) / 2));
        }
        let same_pid = previous.is_some_and(|previous| previous.pid == message.pid);
        if self.app || self.process {
            let names = message.proc.names();
            if self.app {
                let app: &str = if !self.app_repeated && same_pid { "" } else { names.app_name() };
                header.app = Some(column(&mut text, app, self.app_width, self.app_width - 6));
            }
            if self.process {
                let process: &str = if !self.process_repeated && same_pid { "" } else { &names.process_name };
                column(&mut text, process, self.process_width, self.process_width - 6);
            }
        }
        if self.level {
            header.level = Some(text.len());
            let _ = write!(text, " {}  ", message.level.map_or(' ', |level| level.letter()));
        }
        header.text = text;
        header
    }

    pub fn to_json(&self) -> Value {
        Value::object([
            ("timestamp", self.timestamp.into()),
            ("date", self.date.into()),
            ("pid", self.pid.into()),
            ("tid", self.tid.into()),
            ("tag", self.tag.into()),
            ("tagRepeated", self.tag_repeated.into()),
            ("tagColor", self.tag_color.into()),
            ("tagWidth", self.tag_width.into()),
            ("app", self.app.into()),
            ("appRepeated", self.app_repeated.into()),
            ("appWidth", self.app_width.into()),
            ("process", self.process.into()),
            ("processRepeated", self.process_repeated.into()),
            ("processWidth", self.process_width.into()),
            ("level", self.level.into()),
        ])
    }

    /// 缺少或无效的项取 `fallback` 中的值。
    pub fn from_json(json: &Value, fallback: Self) -> Self {
        let flag = |key: &str, fallback| json.get(key).as_bool().unwrap_or(fallback);
        let width = |key: &str, fallback| {
            let value = json.get(key).as_i64().unwrap_or(fallback as i64);
            value.clamp(MIN_WIDTH as i64, MAX_WIDTH as i64) as usize
        };
        Self {
            timestamp: flag("timestamp", fallback.timestamp),
            date: flag("date", fallback.date),
            pid: flag("pid", fallback.pid),
            tid: flag("tid", fallback.tid),
            tag: flag("tag", fallback.tag),
            tag_repeated: flag("tagRepeated", fallback.tag_repeated),
            tag_color: flag("tagColor", fallback.tag_color),
            tag_width: width("tagWidth", fallback.tag_width),
            app: flag("app", fallback.app),
            app_repeated: flag("appRepeated", fallback.app_repeated),
            app_width: width("appWidth", fallback.app_width),
            process: flag("process", fallback.process),
            process_repeated: flag("processRepeated", fallback.process_repeated),
            process_width: width("processWidth", fallback.process_width),
            level: flag("level", fallback.level),
        }
    }
}

/// 追加一列：不足时补空格，过长时保留末尾 `suffix` 个字符，中间以省略号代替。
fn column(out: &mut String, text: &str, width: usize, suffix: usize) -> Column {
    let start = out.len();
    let count = text.chars().count();
    let cut = count > width;
    if cut {
        out.extend(text.chars().take(width - suffix - 3));
        out.push_str("...");
        out.extend(text.chars().skip(count - suffix));
    } else {
        out.push_str(text);
    }
    let text_end = out.len();
    out.extend(std::iter::repeat_n(' ', width.saturating_sub(count)));
    let end = out.len();
    out.push(' ');
    Column { start, text_end, end, cut }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::logcat::message::LogLevel;
    use crate::logcat::message::fixtures::{message, proc};

    #[test]
    fn headers() {
        let m = Message { pid: 1, tid: 20001, ..message(LogLevel::Warn, "Tag1", "com.example.app1", "message") };
        let long = "com.long.company.name.app2";
        let other = Message { pid: 10001, proc: proc(10001, long), ..message(LogLevel::Warn, "LongCompanyNameTag1", long, "message") };
        // 时间与本机时区有关，只比较之后的部分。
        let standard = Format::standard();
        let expected = "    1-20001 Tag1                    com.example.app1                     W  ";
        assert_eq!(&standard.header(&m, None).text[24..], expected);
        let expected = "10001-2     LongCompanyNameTag1     com.long.company.name.app2           W  ";
        assert_eq!(&standard.header(&other, None).text[24..], expected);
        assert_eq!(&Format::compact().header(&m, None).text[12..], "  W  ");
        let mut f = Format { timestamp: false, tid: false, tag_width: 15, app_width: 20, ..standard.clone() };
        assert_eq!(f.header(&other, None).text, "10001 LongCo...meTag1 com...pany.name.app2  W  ");
        f.tag_repeated = false;
        f.app_repeated = false;
        assert_eq!(f.header(&other, Some(&other)).text, format!("10001 {}  W  ", " ".repeat(36)));
        let no_tag = message(LogLevel::Warn, "", "a", "x");
        assert!(f.header(&no_tag, Some(&other)).text.starts_with("1     <no-tag>        a "));
        for each in [&standard, &Format::compact(), &f] {
            assert_eq!(each.header(&m, None).text.len(), each.header_width());
        }
        let saved = json::parse(&f.to_json().to_string()).unwrap();
        assert_eq!(Format::from_json(&saved, Format::standard()), f);
    }
}
