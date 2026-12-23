//! 过滤语法的解析。语法、优先级与隐式分组规则同 Android Studio：
//!
//! - `&` 的优先级高于 `|`，括号内只能有一个表达式。
//! - 顶层相邻的条件中，同一字段之间为「或」，不同字段之间为「与」，取反的条件各自为「与」。
//! - 解析失败时把整段文字当作普通文字匹配整行。

use std::sync::Arc;

use crate::logcat::filter::{Field, Filter, GroupKey, Kind, Matcher};
use crate::logcat::filter_lexer::{Token, Type, tokenize};
use crate::logcat::message::LogLevel;
use crate::logcat::pattern::Pattern;
use crate::project::Project;
use crate::util::Needle;

const FIREBASE_TAGS: &str = "^(AppInstallOperation|AppInviteActivity|AppInviteAgent|AppInviteAnalytics|AppInviteLogger|\
    BackgroundTask|ClassMapper|Connection|DataOperation|EventRaiser|FA|FirebaseAppIndex|\
    FirebaseDatabase|FirebaseInstanceId|FirebaseMessaging|FirebaseRemoteConfig|NetworkRequest|\
    Persistence|PersistentConnection|RepoOperation|RunLoop|StorageTask|SyncTree|Transaction|\
    WebSocket)$";

/// 语法有误。具体原因不显示给用户，输入框中只标出无效的值。
#[derive(Debug)]
pub struct SyntaxError;

type Parsed = Result<Filter, SyntaxError>;

#[derive(Clone)]
pub struct FilterParser {
    project: Arc<Project>,
    clock: fn() -> i64,
}

impl FilterParser {
    pub fn new(project: Arc<Project>, clock: fn() -> i64) -> Self {
        Self { project, clock }
    }

    /// 返回过滤条件，文字为空时返回 `None`（不过滤）。
    pub fn parse(&self, text: &str, match_case: bool) -> Option<Filter> {
        if text.is_empty() {
            return None;
        }
        Some(self.parse_strict(text, match_case).unwrap_or_else(|SyntaxError| whole_text(text, match_case)))
    }

    pub fn is_valid(&self, text: &str) -> bool {
        text.is_empty() || self.parse_strict(text, true).is_ok()
    }

    fn parse_strict(&self, text: &str, match_case: bool) -> Parsed {
        if text.trim().is_empty() {
            return Ok(whole_text(text, match_case));
        }
        let mut tokens = tokenize(text);
        tokens.retain(|token| token.kind != Type::Space);
        let mut cursor = Cursor { parser: self, tokens: &tokens, match_case };
        let mut groups: Vec<(Option<GroupKey>, Vec<Filter>)> = Vec::new();
        while !cursor.tokens.is_empty() {
            let filter = cursor.or()?;
            let key = filter.group_key();
            match groups.iter_mut().find(|(other, _)| key.is_some() && *other == key) {
                Some((_, group)) => group.push(filter),
                None => groups.push((key, vec![filter])),
            }
        }
        Ok(combine(true, groups.into_iter().map(|(_, group)| combine(false, group)).collect()))
    }
}

/// 去掉 `name:` 条件，仅用于显示。
pub fn without_name(text: &str) -> String {
    let tokens = tokenize(text);
    let mut out = String::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].text == "name:" {
            while i + 1 < tokens.len() && !tokens[i].is_key_value() {
                i += 1;
            }
            if tokens.get(i + 1).is_some_and(|next| next.kind == Type::Space) {
                i += 1;
            }
        } else {
            out.push_str(tokens[i].text);
        }
        i += 1;
    }
    out.trim().to_owned()
}

/// 键值对的值是否有效，用于在输入框中标出错误。
pub fn is_valid_value(key: &str, value: &str) -> bool {
    match key {
        "level:" => LogLevel::by_name(&value.to_lowercase()).is_some(),
        "age:" => age(value).is_some(),
        "is:" => matches!(value, "crash" | "firebase" | "stacktrace") || LogLevel::by_name(value).is_some(),
        _ => true,
    }
}

fn age(value: &str) -> Option<(i64, char)> {
    let unit = value.chars().last().filter(|unit| "smhd".contains(*unit))?;
    let count = &value[..value.len() - 1];
    count.bytes().all(|b| b.is_ascii_digit()).then(|| count.parse().ok()).flatten().map(|count| (count, unit))
}

fn whole_text(text: &str, match_case: bool) -> Filter {
    implicit(text, match_case, 0, text.len())
}

fn implicit(text: &str, match_case: bool, start: usize, end: usize) -> Filter {
    let matcher = Matcher::Contains(Needle::new(text, match_case));
    Filter { start, end, kind: Kind::Text { field: Field::ImplicitLine, matcher, negated: false } }
}

fn combine(all: bool, mut parts: Vec<Filter>) -> Filter {
    if parts.len() == 1 { parts.remove(0) } else { Filter::group(all, parts) }
}

struct Cursor<'a> {
    parser: &'a FilterParser,
    tokens: &'a [Token<'a>],
    match_case: bool,
}

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Result<Token<'a>, SyntaxError> {
        let (first, rest) = self.tokens.split_first().ok_or(SyntaxError)?;
        self.tokens = rest;
        Ok(*first)
    }

    fn take(&mut self, kind: Type) -> Option<Token<'a>> {
        if self.tokens.first()?.kind == kind { self.next().ok() } else { None }
    }

    fn or(&mut self) -> Parsed {
        let mut parts = vec![self.and()?];
        while self.take(Type::Or).is_some() {
            parts.push(self.and()?);
        }
        Ok(combine(false, parts))
    }

    fn and(&mut self) -> Parsed {
        let mut parts = vec![self.primary()?];
        while self.take(Type::And).is_some() {
            parts.push(self.primary()?);
        }
        Ok(combine(true, parts))
    }

    fn primary(&mut self) -> Parsed {
        let token = self.next()?;
        match token.kind {
            Type::Value => Ok(implicit(&token.value(), self.match_case, token.start, token.end())),
            Type::Key => self.key_value(token, Type::KeyValue),
            Type::StringKey => self.key_value(token, Type::StringKeyValue),
            Type::RegexKey => self.key_value(token, Type::RegexKeyValue),
            Type::LeftParen => {
                if self.take(Type::RightParen).is_some() {
                    return Ok(Filter::group(true, Vec::new()));
                }
                let inner = self.or()?;
                self.take(Type::RightParen).ok_or(SyntaxError)?;
                Ok(inner)
            }
            _ => Err(SyntaxError),
        }
    }

    fn key_value(&mut self, key: Token, kind: Type) -> Parsed {
        let value = self.take(kind).ok_or(SyntaxError)?;
        let mut filter = self.create(key.text, &value)?;
        filter.start = key.start;
        filter.end = value.end();
        Ok(filter)
    }

    fn create(&self, key: &str, token: &Token) -> Parsed {
        let raw = token.text;
        let level =
            |exact| LogLevel::by_name(&raw.to_lowercase()).map(|level| Filter::new(Kind::Level { level, exact })).ok_or(SyntaxError);
        if !is_valid_value(key, raw) {
            return Err(SyntaxError);
        }
        match (key, raw) {
            ("level:", _) => return level(false),
            ("age:", _) => return age(raw).map(|(count, unit)| Filter::age(count, unit, self.parser.clock)).ok_or(SyntaxError),
            ("name:", _) => return Ok(Filter::new(Kind::Name(token.value()))),
            ("is:", "crash") => return Ok(Filter::new(Kind::Crash)),
            ("is:", "stacktrace") => return Ok(Filter::new(Kind::StackTrace)),
            ("is:", "firebase") => {
                let matcher = regex_matcher(FIREBASE_TAGS.to_owned(), true)?;
                return Ok(Filter::new(Kind::Text { field: Field::Tag, matcher, negated: false }));
            }
            ("is:", _) => return level(true),
            _ => {}
        }
        let text = token.value();
        if key == "package:" && text == "mine" && self.parser.project.is_android() {
            return Ok(Filter::new(Kind::Mine { project: self.parser.project.clone(), ids: self.parser.project.application_ids() }));
        }
        let positive = key.strip_prefix('-').unwrap_or(key);
        let matcher = if key.ends_with("~:") {
            regex_matcher(text, self.match_case)?
        } else if key.ends_with("=:") {
            Matcher::Exact { text, match_case: self.match_case }
        } else {
            Matcher::Contains(Needle::new(&text, self.match_case))
        };
        let field = match positive.trim_end_matches([':', '~', '=']) {
            "tag" => Field::Tag,
            "package" => Field::Package,
            "process" => Field::Process,
            "message" => Field::Message,
            _ => Field::Line,
        };
        Ok(Filter::new(Kind::Text { field, matcher, negated: positive.len() < key.len() }))
    }
}

fn regex_matcher(text: String, match_case: bool) -> Result<Matcher, SyntaxError> {
    let pattern = Pattern::compile(&text, match_case).ok_or(SyntaxError)?;
    Ok(Matcher::Regex { text, pattern })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logcat::message::fixtures::{NOW, message};
    use crate::logcat::message::{LogLevel, Message};

    fn parser() -> FilterParser {
        FilterParser::new(Arc::new(Project::new(std::path::PathBuf::new(), None, "com.example.mine")), || NOW)
    }

    #[track_caller]
    fn matches(message: &Message, expected: bool, filters: &[&str]) {
        for text in filters {
            let mut filter = parser().parse(text, false).unwrap();
            filter.prepare();
            assert_eq!(filter.matches(message), expected, "{text}");
        }
    }

    #[test]
    fn syntax() {
        let m = message(LogLevel::Info, "MyTag", "com.example.app", "Hello foo bar");
        matches(
            &m,
            true,
            &[
                "tag:mytag",
                "tag: MyTag",
                "tag:'My'",
                "tag:\"yTa\"",
                "tag=:MyTag",
                "tag~:^My.*g$",
                "message:foo\\ bar",
                "message:'foo bar'",
                "-tag:Other",
                "-tag=:My",
                "-tag~:^Tag",
                "package:example",
                "process:example",
                "line:hello",
                "Hello foo",
                "level:info",
                "level:DEBUG",
                "is:info",
            ],
        );
        let others = ["tag:Other", "tag=:My", "tag~:^Tag", "-tag:My", "-tag=:MyTag", "-tag~:^My", "level:WARN", "is:debug"];
        matches(&m, false, &others);
        matches(&m, false, &["foo baz tag:My message:nope"]);
        assert!(!parser().parse("tag:mytag", true).unwrap().matches(&m));
        assert!(!parser().parse("tag~:mytag", true).unwrap().matches(&m));
        assert!(parser().parse("", false).is_none());
        let quotes = message(LogLevel::Info, "T", "a.b", "say 'x' \"y\" a\\b");
        matches(&quotes, true, &["message:\\'x\\'", "message:\\\"y\\\"", "message:a\\\\b"]);
    }

    #[test]
    fn grouping() {
        let a = message(LogLevel::Info, "A", "a.b", "one");
        let b = message(LogLevel::Info, "B", "a.b", "two");
        // 同一字段之间为「或」，不同字段之间为「与」，取反的条件各自为「与」。
        let yes = ["tag:A tag:B", "tag:A tag:B message:one", "-tag:B -tag:C", "f1 & f2 | tag:A", "(tag:A | tag:B) & one", "tag:A & ()"];
        matches(&a, true, &yes);
        let no = ["tag:A tag:B message:two", "-tag:A -tag:B", "tag:A & tag:B", "(tag:A | tag:B) & two", "tag:A & two | tag:B"];
        matches(&a, false, &no);
        matches(&b, true, &["tag:A tag:B", "tag:A | tag:B & two"]);
    }

    #[test]
    fn keywords() {
        let trace = "FATAL EXCEPTION: main\njava.lang.E: x\n\tat a.B.c(B.java:1)\n\tat a.B.d(B.java:2)";
        let mut crash = message(LogLevel::Error, "AndroidRuntime", "a.b", trace);
        crash.timestamp = NOW - 90_000;
        matches(&crash, true, &["is:crash", "is:stacktrace", "age:2m", "age:1h", "age:1d", "level:error", "package:a.b"]);
        matches(&crash, false, &["age:89s", "age:1m", "is:firebase", "package:mine", "level:assert"]);
        matches(&message(LogLevel::Assert, "libc", "a.b", "Fatal signal"), true, &["is:crash", "is:assert"]);
        matches(&message(LogLevel::Error, "AndroidRuntime", "a.b", "other"), false, &["is:crash", "is:stacktrace"]);
        matches(&message(LogLevel::Info, "FA", "com.example.mine", "x"), true, &["is:firebase", "package:mine"]);
        matches(&message(LogLevel::Info, "FAQ", "com.example.mine.x", "x"), false, &["is:firebase", "package:mine"]);
    }

    #[test]
    fn invalid_filter_is_plain_text() {
        for text in ["level: Invalid", "age: 12", "age: 1x", "tag~:\\", "key: 'foo", "is:foo", "(tag:a", "tag:a |"] {
            assert!(!parser().is_valid(text), "{text}");
            let m = message(LogLevel::Info, "T", "a.b", &format!("before {text} after"));
            assert!(parser().parse(text, true).unwrap().matches(&m), "{text}");
        }
        for text in ["age:10s", "level:VERBOSE", "a | b", "((a))", "f1 & () & f4", " "] {
            assert!(parser().is_valid(text), "{text}");
        }
    }

    #[test]
    fn names_and_positions() {
        for text in [
            "name:foo package:app",
            "package:app name:foo",
            "package:app name:  foo",
            "name:'foo' package:app",
            "name:foo package:app name:foo",
        ] {
            assert_eq!(without_name(text).trim(), "package:app", "{text}");
        }
        assert_eq!(parser().parse("level:INFO tag:bar name:Name", false).unwrap().name(), Some("Name"));
        assert_eq!(parser().parse("name:\"Name2\"", false).unwrap().name(), Some("Name2"));
        let filter = parser().parse("(f1 | f2) & (f3 | f4)", false).unwrap();
        let found: Vec<usize> = [0, 1, 2, 3, 5, 6, 7, 8, 13, 15, 19, 23].into_iter().filter(|at| filter.at(*at).is_some()).collect();
        assert_eq!(found, [1, 2, 6, 7, 13, 19]);
    }
}
