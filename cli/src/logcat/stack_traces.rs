//! 把堆栈末尾的 `... N more` 还原为外层异常中对应的帧，还原出的行以标记结尾，默认折叠。

use crate::util::regex;

pub const EXPANDED_MARKER: char = '\u{A0}';

pub fn is_frame(line: &str) -> bool {
    line.contains("at ") && regex!(r"^(?-u:\s)*at .+\(.+\)$").is_match(line)
}

pub fn was_expanded(line: &str) -> bool {
    line.ends_with(EXPANDED_MARKER) && regex!("^(?-u:\\s)+at .+\u{A0}$").is_match(line)
}

/// 去掉标记，得到原文。
pub fn without_markers(text: &str) -> String {
    text.replace(EXPANDED_MARKER, "")
}

pub fn expand(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut current: Vec<String> = Vec::new();
    let mut outer: Vec<String> = Vec::new();
    let mut in_trace = false;
    for line in lines {
        if is_frame(line) {
            in_trace = true;
            current.push(line.clone());
        } else if in_trace {
            if regex!(r"^(?-u:\s)*Caused by:.+$").is_match(line) {
                outer = std::mem::take(&mut current);
            } else if let Some(elided) = regex!(r"^(?-u:\s)*... ([0-9]+) more$").captures(line) {
                let count = elided[1].parse().unwrap_or(usize::MAX);
                if count <= outer.len() {
                    for frame in &outer[outer.len() - count..] {
                        out.push(format!("{frame}{EXPANDED_MARKER}"));
                        current.push(frame.clone());
                    }
                    continue;
                }
            } else {
                in_trace = false;
                current.clear();
                outer.clear();
            }
        }
        out.push(line.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_omitted_frames() {
        let lines: Vec<String> = [
            "High: Mid: Low",
            "   at Junk.a(Junk.java:13)",
            "   at Junk.main(Junk.java:4)",
            "Caused by: Mid: Low",
            "   at Junk.c(Junk.java:23)",
            "   at Junk.b(Junk.java:17)",
            "   at Junk.a(Junk.java:11)",
            "   ... 1 more",
            "Caused by: Low",
            "   at Junk.e(Junk.java:30)",
            "   at Junk.d(Junk.java:27)",
            "   at Junk.c(Junk.java:21)",
            "   ... 3 more",
        ]
        .map(str::to_owned)
        .into();
        let frame = |at: &str| format!("   at Junk.{at}{EXPANDED_MARKER}");
        let mut expected = lines[..7].to_vec();
        expected.push(frame("main(Junk.java:4)"));
        expected.extend_from_slice(&lines[8..12]);
        expected.extend(["b(Junk.java:17)", "a(Junk.java:11)", "main(Junk.java:4)"].map(frame));
        assert_eq!(expand(&lines), expected);

        // 帧数不足时保持原样。
        let mut short = lines[..7].to_vec();
        short.push("   ... 12 more".into());
        assert_eq!(expand(&short), short);
    }
}
