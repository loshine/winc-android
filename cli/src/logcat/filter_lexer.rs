//! 过滤语法的词法分析。各规则取最长匹配，等长时取排在前面的，与 Android Studio 的 JFlex 规则一致。

use std::sync::LazyLock;

use regex::Regex;

use crate::util::regex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    Key,
    StringKey,
    RegexKey,
    KeyValue,
    StringKeyValue,
    RegexKeyValue,
    Value,
    Or,
    And,
    LeftParen,
    RightParen,
    Space,
    Bad,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub kind: Type,
    pub text: &'a str,
    pub start: usize,
}

impl Token<'_> {
    pub fn end(&self) -> usize {
        self.start + self.text.len()
    }

    pub fn is_key(&self) -> bool {
        matches!(self.kind, Type::Key | Type::StringKey | Type::RegexKey)
    }

    pub fn is_key_value(&self) -> bool {
        matches!(self.kind, Type::KeyValue | Type::StringKeyValue | Type::RegexKeyValue)
    }

    /// 去掉引号与转义后的文字。
    pub fn value(&self) -> String {
        for (quote, escaped) in [('\'', "\\'"), ('"', "\\\"")] {
            if let Some(inner) = self.text.strip_prefix(quote).and_then(|text| text.strip_suffix(quote)) {
                return inner.replace(escaped, &quote.to_string());
            }
        }
        regex!(r#"\\([ :'"\\])"#).replace_all(self.text, "$1").into_owned()
    }
}

type Rules = Vec<(Type, Regex)>;

const SPACE: &str = r"(?-u:\s)+";
const QUOTED: &str = r#"'(?:\\'|[^'])*'|"(?:\\"|[^"])*""#;
const TEXT_KEY: &str = "-?(?:line|message|package|process|tag)";
const NOT_SPACE: &str = r"[^ \t\n\x0B\f\r]";

fn rules(list: &[(Type, &str)]) -> Rules {
    list.iter().map(|(kind, pattern)| (*kind, Regex::new(&format!(r"\A(?:{pattern})")).expect("内置的正则有效"))).collect()
}

static INITIAL: LazyLock<Rules> = LazyLock::new(|| {
    rules(&[
        (Type::StringKey, &format!("{TEXT_KEY}=?:")),
        (Type::RegexKey, &format!("{TEXT_KEY}~:")),
        (Type::Key, "(?:age|level|is|name):"),
        (Type::Or, r"\|"),
        (Type::And, "&"),
        (Type::LeftParen, r"\("),
        (Type::RightParen, r"\)"),
        (Type::Value, &format!(r#"[^'" \t\n\x0B\f\r()](?:\\[ :]|[^ \t\n\x0B\f\r():])*|{QUOTED}"#)),
        (Type::Space, SPACE),
    ])
});
static AFTER_STRING_KEY: LazyLock<Rules> = LazyLock::new(|| after_key(Type::StringKeyValue));
static AFTER_REGEX_KEY: LazyLock<Rules> = LazyLock::new(|| after_key(Type::RegexKeyValue));
static AFTER_KEY: LazyLock<Rules> = LazyLock::new(|| rules(&[(Type::Space, SPACE), (Type::KeyValue, &format!("{NOT_SPACE}+"))]));

fn after_key(kind: Type) -> Rules {
    rules(&[(Type::Space, SPACE), (kind, &format!(r#"[^'" \t\n\x0B\f\r()](?:\\ |[^ \t\n\x0B\f\r()])*|{QUOTED}"#))])
}

pub fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rules = &INITIAL;
    let mut pos = 0;
    while let Some(first) = text[pos..].chars().next() {
        let mut kind = Type::Bad;
        let mut best = 0;
        for (candidate, pattern) in rules.iter() {
            if let Some(found) = pattern.find(&text[pos..])
                && found.len() > best
            {
                best = found.len();
                kind = *candidate;
            }
        }
        let size = if best > 0 { best } else { first.len_utf8() };
        let token = Token { kind, text: &text[pos..pos + size], start: pos };
        rules = match kind {
            Type::StringKey => &AFTER_STRING_KEY,
            Type::RegexKey => &AFTER_REGEX_KEY,
            Type::Key => &AFTER_KEY,
            _ if token.is_key_value() => &INITIAL,
            _ => rules,
        };
        tokens.push(token);
        pos += size;
    }
    tokens
}
