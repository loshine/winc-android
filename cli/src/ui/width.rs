//! 字符在终端中占用的列数。

use std::cmp::Ordering;

use unicode_general_category::{GeneralCategory, get_general_category};

const TAB: i32 = 4;

/// 占两列的区间。
const WIDE: &[(u32, u32)] = &[
    (0x1100, 0x115F),
    (0x231A, 0x231B),
    (0x2329, 0x232A),
    (0x23E9, 0x23EC),
    (0x23F0, 0x23F0),
    (0x23F3, 0x23F3),
    (0x25FD, 0x25FE),
    (0x2614, 0x2615),
    (0x2648, 0x2653),
    (0x267F, 0x267F),
    (0x2693, 0x2693),
    (0x26A1, 0x26A1),
    (0x26AA, 0x26AB),
    (0x26BD, 0x26BE),
    (0x26C4, 0x26C5),
    (0x26CE, 0x26CE),
    (0x26D4, 0x26D4),
    (0x26EA, 0x26EA),
    (0x26F2, 0x26F3),
    (0x26F5, 0x26F5),
    (0x26FA, 0x26FA),
    (0x26FD, 0x26FD),
    (0x2705, 0x2705),
    (0x270A, 0x270B),
    (0x2728, 0x2728),
    (0x274C, 0x274C),
    (0x274E, 0x274E),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2795, 0x2797),
    (0x27B0, 0x27B0),
    (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C),
    (0x2B50, 0x2B50),
    (0x2B55, 0x2B55),
    (0x2E80, 0x303E),
    (0x3041, 0x33FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE6F),
    (0xFF00, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x1F004, 0x1F004),
    (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E),
    (0x1F191, 0x1F19A),
    (0x1F200, 0x1F320),
    (0x1F32D, 0x1F335),
    (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3),
    (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4),
    (0x1F3F8, 0x1F43E),
    (0x1F440, 0x1F440),
    (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E),
    (0x1F550, 0x1F567),
    (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596),
    (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F),
    (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2),
    (0x1F6D5, 0x1F6D7),
    (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC),
    (0x1F6F4, 0x1F6FC),
    (0x1F7E0, 0x1F7EB),
    (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF),
    (0x1FA70, 0x1FAFF),
    (0x20000, 0x3FFFD),
];

/// 不占列的字符返回 0。控制字符由 [`printable`] 替换后占一列。
pub fn of_char(c: char) -> i32 {
    let code = u32::from(c);
    if code < 0x300 {
        return i32::from(code != 0xAD);
    }
    match get_general_category(c) {
        GeneralCategory::NonspacingMark
        | GeneralCategory::EnclosingMark
        | GeneralCategory::Format
        | GeneralCategory::LineSeparator
        | GeneralCategory::ParagraphSeparator => 0,
        _ => {
            let found = WIDE.binary_search_by(|&(from, to)| {
                if to < code {
                    Ordering::Less
                } else if from > code {
                    Ordering::Greater
                } else {
                    Ordering::Equal
                }
            });
            if found.is_ok() { 2 } else { 1 }
        }
    }
}

/// 位于第 `column` 列时占用的列数，制表符对齐到下一个制表位。
pub fn at(c: char, column: i32) -> i32 {
    if c == '\t' { TAB - column % TAB } else { of_char(c) }
}

/// 可以安全写到终端的字符，`None` 表示去掉。日志内容不受信任，其中的转义序列会改变终端状态，双向控制符会打乱
/// 布局，因此控制字符换成占位符，格式字符除连接符外一律去掉。
pub fn printable(c: char) -> Option<char> {
    let code = u32::from(c);
    if code < 0x20 {
        return char::from_u32(0x2400 + code);
    }
    if (0x7F..0xA0).contains(&code) {
        return Some('\u{2421}');
    }
    if of_char(c) > 0 {
        return Some(c);
    }
    let mark = matches!(get_general_category(c), GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark);
    (mark || c == '\u{200D}').then_some(c)
}

pub fn of(text: &str) -> i32 {
    text.chars().fold(0, |width, c| width + at(c, width))
}

/// 截断到不超过 `width` 列，被截断时以省略号结尾。
pub fn fit(text: &str, width: i32) -> String {
    if width <= 0 {
        return String::new();
    }
    if of(text) <= width {
        return text.to_owned();
    }
    let mut used = 0;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        let w = at(c, used);
        if used + w > width - 1 {
            break;
        }
        used += w;
        end = i + c.len_utf8();
    }
    format!("{}…", &text[..end])
}

/// 按单词换行，每行不超过 `width` 列，放不下的单词从中间断开。
pub fn wrap(text: &str, width: i32) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while of(rest) > width.max(1) {
            let mut used = 0;
            // 至少放一个字符，否则不会结束。
            let fits = |&(i, c): &(usize, char)| {
                used += at(c, used);
                i == 0 || used <= width
            };
            let end = rest.char_indices().take_while(fits).last().map_or(0, |(i, c)| i + c.len_utf8());
            // 断开处恰好在单词之后时，整段都能放下。
            let at_word = rest[end..].starts_with(' ');
            let end = if at_word { end } else { rest[..end].rfind(' ').filter(|space| *space > 0).unwrap_or(end) };
            lines.push(rest[..end].trim_end().to_owned());
            rest = rest[end..].trim_start();
        }
        if !rest.is_empty() || line.is_empty() {
            lines.push(rest.to_owned());
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_words() {
        assert_eq!(wrap("not enough space\nok", 10), ["not enough", "space", "ok"]);
        assert_eq!(wrap("a /very/long/path", 8), ["a", "/very/lo", "ng/path"]);
        assert_eq!(wrap("空间不足", 5), ["空间", "不足"]);
        assert_eq!(wrap("中文", 1), ["中", "文"]);
    }

    #[test]
    fn measures_and_replaces_control_characters() {
        assert_eq!(of("a中🎉"), 5);
        for c in '\0'..=char::MAX {
            let shown = printable(c);
            assert!(shown.is_none_or(|c| c == '\t' || !c.is_control()), "{:x}", u32::from(c));
        }
    }
}
