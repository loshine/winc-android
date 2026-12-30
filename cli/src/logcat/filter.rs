//! 解析后的过滤条件。

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::logcat::message::{LogLevel, Message};
use crate::logcat::pattern::Pattern;
use crate::project::Project;
use crate::util::{Needle, equals_ignore_case, regex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Tag,
    Package,
    Process,
    Message,
    Line,
    /// 没有写字段名的文字，匹配整行。
    ImplicitLine,
}

impl Field {
    fn display_name(self) -> &'static str {
        match self {
            Self::Tag => "Log tag",
            Self::Package => "Package name",
            Self::Process => "Process name",
            Self::Message => "Log message",
            Self::Line | Self::ImplicitLine => "Log line",
        }
    }

    fn with_value<R>(self, message: &Message, use_value: impl FnOnce(&str) -> R) -> R {
        match self {
            Self::Tag => use_value(&message.tag),
            Self::Package => use_value(&message.proc.names().application_id),
            Self::Process => use_value(&message.proc.names().process_name),
            Self::Message => use_value(&message.text),
            Self::Line | Self::ImplicitLine => use_value(&message.line()),
        }
    }
}

pub enum Matcher {
    Contains(Needle),
    Regex { text: String, pattern: Pattern },
    Exact { text: String, match_case: bool },
}

impl Matcher {
    fn is_match(&self, value: &str) -> bool {
        match self {
            Self::Contains(needle) => needle.is_in(value),
            Self::Regex { pattern, .. } => pattern.is_match(value),
            Self::Exact { text, match_case: true } => value == text,
            Self::Exact { text, match_case: false } => equals_ignore_case(value, text),
        }
    }
}

pub enum Kind {
    /// 与（`all` 为真）或「或」组合。空的「与」匹配所有消息。
    Group {
        all: bool,
        children: Vec<Filter>,
    },
    Text {
        field: Field,
        matcher: Matcher,
        negated: bool,
    },
    /// `level:` 与 `is:级别`。
    Level {
        level: LogLevel,
        exact: bool,
    },
    Age {
        millis: i64,
        description: String,
        clock: fn() -> i64,
    },
    /// `package:mine`：项目自己的应用，以及正文提到其包名的错误日志。
    Mine {
        project: Arc<Project>,
        ids: Arc<BTreeSet<String>>,
    },
    Crash,
    StackTrace,
    Name(String),
}

/// 顶层相邻条件的分组依据，相同者之间为「或」。
#[derive(Clone, Copy, PartialEq)]
pub enum GroupKey {
    Field(Field),
    Level,
    Age,
    Is,
}

pub struct Filter {
    /// 在过滤框中的位置，用于悬停提示。
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

impl Filter {
    pub fn new(kind: Kind) -> Self {
        Self { start: 0, end: 0, kind }
    }

    pub fn group(all: bool, children: Vec<Self>) -> Self {
        Self::new(Kind::Group { all, children })
    }

    pub fn age(count: i64, unit: char, clock: fn() -> i64) -> Self {
        let (word, seconds) = match unit {
            's' => ("second", 1),
            'm' => ("minute", 60),
            'h' => ("hour", 3600),
            _ => ("day", 86400),
        };
        let plural = if count == 1 { "" } else { "s" };
        Self::new(Kind::Age {
            millis: count.saturating_mul(seconds * 1000),
            description: format!("Filter logs from past {count} {word}{plural}"),
            clock,
        })
    }

    pub fn matches(&self, message: &Message) -> bool {
        match &self.kind {
            Kind::Group { all: true, children } => children.iter().all(|child| child.matches(message)),
            Kind::Group { all: false, children } => children.iter().any(|child| child.matches(message)),
            Kind::Text { field, matcher, negated } => field.with_value(message, |value| matcher.is_match(value)) != *negated,
            Kind::Level { level, exact: true } => message.level == Some(*level),
            Kind::Level { level, exact: false } => message.level >= Some(*level),
            Kind::Age { millis, clock, .. } => clock() - message.timestamp <= *millis,
            Kind::Mine { ids, .. } => {
                ids.contains(&**message.proc.names().app_name())
                    || (message.level >= Some(LogLevel::Error) && ids.iter().any(|id| message.text.contains(id.as_str())))
            }
            Kind::Crash => match message.level {
                Some(LogLevel::Error) => message.tag == "AndroidRuntime" && message.text.starts_with("FATAL EXCEPTION"),
                Some(LogLevel::Assert) => message.tag == "DEBUG" || message.tag == "libc",
                _ => false,
            },
            Kind::StackTrace => regex!(r"\n(?-u:\s)*at .+\(.+\)\n").is_match(&message.text),
            Kind::Name(_) => true,
        }
    }

    /// 每批消息开始匹配前调用一次。
    pub fn prepare(&mut self) {
        match &mut self.kind {
            Kind::Group { children, .. } => children.iter_mut().for_each(Self::prepare),
            Kind::Mine { project, ids } => *ids = project.application_ids(),
            _ => {}
        }
    }

    /// 返回 `None` 时单独成组。
    pub fn group_key(&self) -> Option<GroupKey> {
        match &self.kind {
            Kind::Text { negated: true, .. } | Kind::Text { field: Field::ImplicitLine, matcher: Matcher::Contains(_), .. } => None,
            Kind::Text { field, .. } => Some(GroupKey::Field(*field)),
            Kind::Level { .. } => Some(GroupKey::Level),
            Kind::Age { .. } => Some(GroupKey::Age),
            Kind::Crash | Kind::StackTrace => Some(GroupKey::Is),
            Kind::Group { .. } | Kind::Mine { .. } | Kind::Name(_) => None,
        }
    }

    /// `name:` 指定的名称，有多个时以最后一个为准。
    pub fn name(&self) -> Option<&str> {
        match &self.kind {
            Kind::Group { children, .. } => children.iter().rev().find_map(Self::name),
            Kind::Name(name) => Some(name),
            _ => None,
        }
    }

    pub fn description(&self) -> String {
        match &self.kind {
            Kind::Group { .. } => String::new(),
            Kind::Text { field, matcher, negated } => {
                let (verb, text) = match matcher {
                    Matcher::Contains(needle) => (["contains", "does not contain"], needle.text()),
                    Matcher::Regex { text, .. } => (["matches", "does not match"], text.as_str()),
                    Matcher::Exact { text, .. } => (["is exactly", "is not exactly"], text.as_str()),
                };
                format!("{} {} '{text}'", field.display_name(), verb[usize::from(*negated)])
            }
            Kind::Level { level, exact: true } => format!("Filter level {level} only"),
            Kind::Level { level, exact: false } => format!("Filter by {level} or higher"),
            Kind::Age { description, .. } => description.clone(),
            Kind::Mine { project, .. } => {
                let ids: Vec<_> = project.application_ids().iter().cloned().collect();
                if ids.is_empty() {
                    String::from("No project ids detected. Is the project synced?")
                } else {
                    format!("Filter logs from current project id(s): {}", ids.join(", "))
                }
            }
            Kind::Crash => String::from("Filter crashes"),
            Kind::StackTrace => String::from("Filter stack traces"),
            Kind::Name(name) => format!("This filter's name is '{name}'"),
        }
    }

    /// 过滤框中该位置的条件。
    pub fn at(&self, offset: usize) -> Option<&Self> {
        match &self.kind {
            Kind::Group { children, .. } => children.iter().find_map(|child| child.at(offset)),
            _ => (self.start..self.end).contains(&offset).then_some(self),
        }
    }
}
