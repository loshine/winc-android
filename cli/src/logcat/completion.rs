//! 过滤框的补全，候选项与说明同 Android Studio。

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::logcat::filter_lexer::{Type, tokenize};
use crate::logcat::message::LogLevel;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub text: String,
    pub hint: String,
}

/// `from` 到光标之间的文字将被候选项替换。
pub struct Completions {
    pub from: usize,
    pub candidates: Vec<Candidate>,
}

/// 最近出现的值，数量有上限。
#[derive(Default)]
pub struct Recent {
    /// 值与它最近一次出现的次序。
    seen: HashMap<Arc<str>, u64>,
    clock: u64,
}

impl Recent {
    const MAX: usize = 1000;

    pub fn remember(&mut self, value: &str) {
        self.clock += 1;
        if let Some(at) = self.seen.get_mut(value) {
            *at = self.clock;
            return;
        }
        self.seen.insert(value.into(), self.clock);
        if self.seen.len() > Self::MAX
            && let Some(oldest) = self.seen.iter().min_by_key(|(_, at)| **at).map(|(value, _)| value.clone())
        {
            self.seen.remove(&oldest);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }
}

/// 候选值的来源。
pub struct Values<'a> {
    pub tags: &'a Recent,
    pub packages: &'a Recent,
    pub processes: &'a Recent,
    /// 过滤历史，未启用时为空。
    pub history: Vec<String>,
    pub android_project: bool,
}

pub const HINTS: [&str; 6] = [
    "Add ~ to use regex (such as, \"tag~:\" and \"-tag~:\")",
    "Add - to a key to exclude logs with the value (such as, \"-tag:\")",
    "Show only logs from the last day, hour etc.: \"age:1d\", \"age:5h\"",
    "Terms with the same key combine with OR: \"tag:foo tag:bar\" means \"foo or bar\"",
    "Negated terms combine with AND: \"-tag:Foo -tag:Bar\" means \"!foo AND !bar\"",
    "User parenthesis and logical operations: \"tag:Foo & (message:Bar | level:ERROR)\"",
];

const STRING_KEYS: [(&str, &str); 5] =
    [("message", "Log message"), ("package", "Package name"), ("tag", "Log tag"), ("process", "Process name"), ("line", "Log line")];
/// 代表光标处将要输入的内容，使词法分析认为这里有一个值。
const MARKER: char = '\u{E000}';
const MAX_CANDIDATES: usize = 1000;

pub fn complete(text: &str, cursor: usize, values: &Values) -> Completions {
    let marked = format!("{}{MARKER} {}", &text[..cursor], &text[cursor..]);
    let mut previous = None;
    for token in tokenize(&marked) {
        if token.kind == Type::Bad {
            break;
        }
        if cursor < token.end() {
            let prefix = &token.text[..cursor - token.start];
            let mut all = Vec::new();
            if token.kind == Type::Value {
                let quoted = prefix.starts_with(['\'', '"']);
                let after_text = text[..token.start].ends_with(['\'', '"', ')']);
                if !quoted && !after_text {
                    add_keys(prefix, values, &mut all);
                }
            } else if token.is_key_value()
                && let Some(key) = previous
            {
                add_values(key, prefix, values, &mut all);
            }
            return Completions { from: token.start, candidates: matching(all, prefix) };
        }
        if token.kind != Type::Space {
            previous = Some(token.text);
        }
    }
    Completions { from: cursor, candidates: Vec::new() }
}

fn add(out: &mut Vec<Candidate>, text: impl Into<String>, hint: impl Into<String>) {
    out.push(Candidate { text: text.into(), hint: hint.into() });
}

fn add_keys(prefix: &str, values: &Values, out: &mut Vec<Candidate>) {
    for (key, name) in STRING_KEYS {
        add(out, format!("{key}:"), format!("{name} contains string"));
    }
    add(out, "age:", "Filter by max age");
    add(out, "name:", "Specify a name for this filter");
    if prefix.is_empty() {
        add(out, "level:", "Filter by min log level");
        add(out, "is:", "Filter by type of log message");
    } else {
        for level in LogLevel::ALL {
            add(out, format!("level:{} ", level.filter_name()), or_higher(level));
        }
        for value in is_values() {
            add(out, format!("is:{}", value.text), value.hint);
        }
        for (key, name) in STRING_KEYS {
            add(out, format!("-{key}:"), format!("{name} does not contain string"));
            add(out, format!("{key}~:"), format!("{name} matches string"));
            add(out, format!("-{key}~:"), format!("{name} does not match string"));
            add(out, format!("{key}=:"), format!("{name} is exactly string"));
            add(out, format!("-{key}=:"), format!("{name} is not exactly string"));
        }
    }
    for filter in &values.history {
        add(out, filter, "");
    }
    if values.android_project {
        add(out, "package:mine ", "Filter logs from current project id(s)");
    }
}

fn or_higher(level: LogLevel) -> String {
    format!("Filter by {level} or higher")
}

fn is_values() -> Vec<Candidate> {
    let mut out = Vec::new();
    add(&mut out, "crash ", "Filter crashes");
    add(&mut out, "firebase ", "Filter messages produced by Firebase libraries");
    add(&mut out, "stacktrace ", "Filter stack traces");
    for level in LogLevel::ALL {
        add(&mut out, format!("{} ", level.filter_name()), format!("Filter level {level} only"));
    }
    out
}

fn add_values(key: &str, prefix: &str, values: &Values, out: &mut Vec<Candidate>) {
    match key {
        "level:" => {
            let lower = prefix.chars().next().is_none_or(char::is_lowercase);
            for level in LogLevel::ALL {
                add(out, format!("{} ", if lower { level.filter_name() } else { level.name() }), or_higher(level));
            }
        }
        "is:" => out.extend(is_values()),
        "age:" => {
            add(out, "30s ", "Filter logs from past 30 seconds");
            add(out, "5m ", "Filter logs from past 5 minutes");
            add(out, "3h ", "Filter logs from past 3 hours");
            add(out, "1d ", "Filter logs from past 1 day");
        }
        _ => {
            let source = match key.trim_start_matches('-').trim_end_matches([':', '~', '=']) {
                "package" => values.packages,
                "process" => values.processes,
                "tag" => values.tags,
                _ => return,
            };
            if key == "package:" && values.android_project {
                add(out, "mine ", "Filter logs from current project id(s)");
            }
            let sorted: BTreeSet<_> = source.seen.keys().filter(|value| !value.trim().is_empty()).collect();
            for value in sorted {
                add(out, format!("{value} "), "");
            }
        }
    }
}

/// 不区分大小写，以输入开头的排在前面，其余包含输入的排在后面。
fn matching(all: Vec<Candidate>, prefix: &str) -> Vec<Candidate> {
    let wanted = prefix.to_lowercase();
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for candidate in all {
        let text = candidate.text.to_lowercase();
        // 已经完整输入的不再提示。
        if text.trim() == wanted && !wanted.is_empty() {
            continue;
        }
        if text.starts_with(&wanted) {
            starts.push(candidate);
        } else if text.contains(&wanted) {
            contains.push(candidate);
        }
    }
    starts.append(&mut contains);
    starts.truncate(MAX_CANDIDATES);
    starts
}
