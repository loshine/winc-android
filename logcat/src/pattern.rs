//! 用户输入的正则。语法同 Android Studio（即 Java 的正则）：支持环视与反向引用，`\w`、`\d`、`\s`、`\b` 只认 ASCII。

use std::ops::Range;

use fancy_regex::{Regex, RegexBuilder};

pub struct Pattern(Regex);

impl Pattern {
    /// 表达式无效时返回 `None`。
    pub fn compile(text: &str, match_case: bool) -> Option<Self> {
        RegexBuilder::new(&translate(text)).case_insensitive(!match_case).build().ok().map(Self)
    }

    /// 按原样匹配整段文字。
    pub fn literal(text: &str, match_case: bool) -> Option<Self> {
        RegexBuilder::new(&regex::escape(text)).case_insensitive(!match_case).build().ok().map(Self)
    }

    /// 回溯过多而放弃时视为不匹配。
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text).unwrap_or(false)
    }

    /// 所有不为空的匹配。
    pub fn find_all<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.0.find_iter(text).map_while(Result::ok).map(|found| found.range()).filter(|range| !range.is_empty())
    }
}

/// 把 Java 正则中含义不同的部分换成等价的写法。
fn translate(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let Some(c) = rest.chars().next() else {
            out.push('\\');
            break;
        };
        rest = &rest[c.len_utf8()..];
        match c {
            'w' => out.push_str("[A-Za-z0-9_]"),
            'W' => out.push_str("[^A-Za-z0-9_]"),
            'd' => out.push_str("[0-9]"),
            'D' => out.push_str("[^0-9]"),
            's' => out.push_str(r"[ \t\n\x0B\f\r]"),
            'S' => out.push_str(r"[^ \t\n\x0B\f\r]"),
            'h' => out.push_str(r"[ \t\x{A0}\x{1680}\x{180E}\x{2000}-\x{200A}\x{202F}\x{205F}\x{3000}]"),
            'R' => out.push_str(r"(?:\r\n|[\n\x0B\f\r\x{85}\x{2028}\x{2029}])"),
            'b' => out.push_str("(?:(?<=[A-Za-z0-9_])(?![A-Za-z0-9_])|(?<![A-Za-z0-9_])(?=[A-Za-z0-9_]))"),
            'B' => out.push_str("(?:(?<=[A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<![A-Za-z0-9_])(?![A-Za-z0-9_]))"),
            'Q' => {
                let end = rest.find(r"\E").unwrap_or(rest.len());
                out.push_str(&regex::escape(&rest[..end]));
                rest = rest.get(end + 2..).unwrap_or_default();
            }
            _ => {
                out.push('\\');
                out.push(c);
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, text: &str) -> Vec<String> {
        Pattern::compile(pattern, true).unwrap().find_all(text).map(|range| text[range].to_owned()).collect()
    }

    #[test]
    fn follows_java_syntax() {
        assert_eq!(found(r"\w+", "ab中c٣"), ["ab", "c"]);
        assert_eq!(found(r"[\d.]+", "1.2 ٣"), ["1.2"]);
        assert_eq!(found(r"\bid\b", "中id中 aid id"), ["id", "id"]);
        assert_eq!(found(r"\Qa.b\E+", "a.bb axb"), ["a.bb"]);
        assert_eq!(found(r"(?<=x)(a)\1", "xaa aa"), ["aa"]);
        assert!(Pattern::compile("[", true).is_none());
        assert!(Pattern::literal("A.", false).unwrap().is_match("xa.") && !Pattern::literal("A.", true).unwrap().is_match("a."));
    }
}
