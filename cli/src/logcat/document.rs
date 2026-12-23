//! 日志区显示的内容。
//!
//! 行以递增的编号标识，开头的行被裁掉后编号不变。折叠区域连同其前面的换行一起收起，占位文字接在上一行末尾，
//! 所以屏幕上的一行可能对应多行内容；软换行时一行内容又可能占屏幕多行。[`Row`] 是屏幕行，[`Para`] 是折叠后连成
//! 一行的内容。文字中的位置都以字节为单位。

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::Arc;

use crate::logcat::folding;
use crate::logcat::format::{Format, Header};
use crate::logcat::message::Message;
use crate::logcat::stack_traces;
use crate::ui::width;
use crate::util::length;

/// 内容中的位置，`column` 是行内的字节偏移。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
pub struct Pos {
    pub line: usize,
    pub column: usize,
}

impl Pos {
    pub fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

/// 一行内容。
pub struct Line {
    /// 用户在日志区输入的文字没有对应的消息。
    pub message: Option<Arc<Message>>,
    /// 在消息中是第几行。
    pub index: usize,
    pub text: String,
    /// 只有消息的首行有，其 `text` 已并入行的文字。
    pub header: Option<Box<Header>>,
    /// 正文的开头。
    pub body: usize,
    length: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Region {
    pub start: usize,
    pub end: usize,
    /// 默认折叠的内部调用，否则是还原出的帧。
    internal: bool,
    expanded: bool,
}

impl Region {
    fn placeholder(&self) -> String {
        let count = self.end - self.start + 1;
        match (self.internal, count) {
            (false, _) => format!("<{count} more...>"),
            (true, 1) => String::from(" <1 internal line>"),
            (true, _) => format!(" <{count} internal lines>"),
        }
    }

    fn contains(&self, line: usize) -> bool {
        self.start <= line && line <= self.end
    }
}

/// 段落中的一截：一行内容，或折叠区域的占位文字。
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub region: Option<Region>,
}

pub struct Para<'a> {
    pub line: usize,
    pub next: usize,
    pub text: Cow<'a, str>,
    pub segments: Vec<Segment>,
}

impl Para<'_> {
    pub fn at(&self, offset: usize) -> &Segment {
        self.segments.iter().find(|segment| offset < segment.end).unwrap_or(&self.segments[self.segments.len() - 1])
    }

    pub fn position(&self, offset: usize) -> Pos {
        let segment = self.at(offset);
        let column = if segment.region.is_some() { 0 } else { offset.min(segment.end) - segment.start };
        Pos::new(segment.line, column)
    }

    /// 屏幕行中第 `column` 列的字符在段落中的偏移。
    pub fn offset(&self, row: &Row, column: i32) -> usize {
        let mut x = 0;
        for (i, c) in self.text[row.from..row.to].char_indices() {
            x += width::at(c, x);
            if x > column {
                return row.from + i;
            }
        }
        row.to
    }
}

/// 屏幕行，是段落文字的 `[from, to)` 部分。
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row {
    pub line: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct Document {
    lines: VecDeque<Line>,
    rows: VecDeque<Row>,
    /// 按开头排序，相互之间只有嵌套，没有部分重叠。
    regions: Vec<Region>,
    /// 用户添加的折叠规则，之后加入的内容与 [`Document::refold`] 会用到。
    pub foldings: Vec<String>,
    base: usize,
    size: usize,
    previous: Option<Arc<Message>>,
    /// 软换行的列数，0 表示不换行。
    wrap: i32,
    widest: usize,
    version: u64,
}

impl Document {
    pub fn clear(&mut self) {
        self.base += self.lines.len();
        self.lines.clear();
        self.rows.clear();
        self.regions.clear();
        self.size = 0;
        self.previous = None;
        self.widest = 0;
        self.version += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// 内容或排版每次变化后都不同。
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn first_line(&self) -> usize {
        self.base
    }

    /// 最后一行之后的编号。
    pub fn end_line(&self) -> usize {
        self.base + self.lines.len()
    }

    pub fn line(&self, id: usize) -> &Line {
        &self.lines[id - self.base]
    }

    pub fn row_count(&self) -> i32 {
        self.rows.len() as i32
    }

    pub fn row(&self, index: i32) -> Row {
        self.rows[index as usize]
    }

    /// 最宽一行的估计列数，用于横向滚动。
    pub fn widest(&self) -> i32 {
        self.widest as i32
    }

    pub fn append(&mut self, messages: &[Arc<Message>], format: &Format, soft_wrap: bool) {
        let start = self.end_line();
        let indent = if soft_wrap { String::new() } else { " ".repeat(format.header_width()) };
        for message in messages {
            let system = message.is_system();
            for (index, body) in message.text.split('\n').enumerate() {
                let mut header = None;
                let mut text = if system {
                    String::new()
                } else if index == 0 {
                    let mut first = format.header(message, self.previous.as_deref());
                    let text = std::mem::take(&mut first.text);
                    header = Some(Box::new(first));
                    text
                } else {
                    indent.clone()
                };
                let body_start = if index == 0 { text.len() } else { 0 };
                text.push_str(body);
                self.add(Line { message: Some(message.clone()), index, text, header, body: body_start, length: 0 });
            }
            if !system {
                self.previous = Some(message.clone());
            }
        }
        self.finish_append(start);
    }

    pub fn append_user_input(&mut self, text: String) {
        let start = self.end_line();
        self.add(Line { message: None, index: 0, text, header: None, body: 0, length: 0 });
        self.finish_append(start);
    }

    fn add(&mut self, mut line: Line) {
        line.length = length(&line.text);
        self.size += line.length + 1;
        self.lines.push_back(line);
    }

    fn finish_append(&mut self, start: usize) {
        if start == self.end_line() {
            return;
        }
        self.version += 1;
        self.detect(start, true);
        self.detect(start, false);
        // 新的折叠区域可能接在原来的最后一段上，重排最后一段。
        let mut from = start;
        while let Some(last) = self.rows.back().copied().filter(|last| from == start || last.line == from) {
            from = last.line;
            self.rows.pop_back();
        }
        self.layout(from);
    }

    /// 从开头裁到不超过 `limit` 个字符，始终保留最后一条消息，返回裁掉的屏幕行数。
    pub fn trim(&mut self, limit: usize) -> i32 {
        let last = self.lines.iter().rposition(|line| line.index == 0).unwrap_or(0);
        let mut left = self.size;
        let mut count = 0;
        while count < last && (left > limit || self.lines[count].index > 0) {
            left -= self.lines[count].length + 1;
            count += 1;
        }
        if count == 0 {
            return 0;
        }
        self.version += 1;
        self.size = left;
        self.lines.drain(..count);
        self.base += count;
        let base = self.base;
        let stale = self.regions.partition_point(|region| region.start <= base);
        let cut = self.regions.drain(..stale).fold(false, |cut, region| cut | (region.end >= base));
        let before = self.rows.len();
        if cut {
            self.rows.clear();
            self.layout(base);
        } else {
            let gone = self.rows.partition_point(|row| row.line < base);
            self.rows.drain(..gone);
        }
        before as i32 - self.rows.len() as i32
    }

    // ---- 折叠 ----

    fn folds(&self, id: usize, internal: bool) -> bool {
        let text = &self.line(id).text;
        if internal { folding::is_internal(text, &self.foldings) } else { stack_traces::was_expanded(text) }
    }

    fn detect(&mut self, from: usize, internal: bool) {
        let mut id = from;
        while id < self.end_line() {
            if self.folds(id, internal) {
                let mut start = id;
                if id == from
                    && id > self.base
                    && let Some(last) = self.regions.last().copied()
                    && last.end == id - 1
                    && last.internal == internal
                {
                    start = last.start;
                    self.regions.pop();
                }
                while id + 1 < self.end_line() && self.folds(id + 1, internal) {
                    id += 1;
                }
                self.add_region(Region { start, end: id, internal, expanded: false });
            }
            id += 1;
        }
    }

    /// 区域之间只能嵌套，与已有区域部分重叠的不加入。
    fn add_region(&mut self, region: Region) {
        let mut at = self.regions.len();
        for (i, other) in self.regions.iter().enumerate().rev() {
            if other.end + 1 < region.start && other.start < region.start {
                break;
            }
            let apart = other.end < region.start || region.end < other.start;
            let nested =
                (other.start >= region.start && other.end <= region.end) || (region.start >= other.start && region.end <= other.end);
            if !apart && !nested {
                return;
            }
            if other.start > region.start {
                at = i;
            }
        }
        self.regions.insert(at, region);
    }

    /// 重新检测所有折叠。
    pub fn refold(&mut self) {
        self.regions.clear();
        self.detect(self.base, true);
        self.detect(self.base, false);
        self.relayout();
    }

    /// 从该行开始的、收起的最大区域。
    fn collapsed_at(&self, start: usize) -> Option<Region> {
        let first = self.regions.partition_point(|region| region.start < start);
        let same = self.regions[first..].iter().take_while(|region| region.start == start);
        same.filter(|region| !region.expanded).max_by_key(|region| region.end).copied()
    }

    pub fn set_expanded(&mut self, region: &Region, expanded: bool) {
        let same = |other: &&mut Region| (other.start, other.end, other.internal) == (region.start, region.end, region.internal);
        if let Some(found) = self.regions.iter_mut().find(same) {
            found.expanded = expanded;
            self.relayout();
        }
    }

    /// 包含该行的已展开区域。
    pub fn expanded_at(&self, id: usize) -> Option<Region> {
        self.regions.iter().find(|region| region.expanded && region.contains(id)).copied()
    }

    pub fn is_hidden(&self, id: usize) -> bool {
        self.regions.iter().take_while(|region| region.start <= id).any(|region| !region.expanded && id <= region.end)
    }

    /// 展开所有盖住该行的区域。
    pub fn reveal(&mut self, id: usize) {
        let mut changed = false;
        for region in self.regions.iter_mut().filter(|region| !region.expanded && region.contains(id)) {
            region.expanded = true;
            changed = true;
        }
        if changed {
            self.relayout();
        }
    }

    // ---- 排版 ----

    /// 从指定的可见行开始组成一段。
    pub fn para(&self, id: usize) -> Para<'_> {
        let region = if id == self.base { self.collapsed_at(id) } else { None };
        let (mut text, mut next) = match &region {
            Some(region) => (Cow::Owned(region.placeholder()), region.end + 1),
            None => (Cow::Borrowed(self.line(id).text.as_str()), id + 1),
        };
        let mut segments = vec![Segment { start: 0, end: text.len(), line: id, region }];
        while next < self.end_line()
            && let Some(region) = self.collapsed_at(next)
        {
            let start = text.len();
            text.to_mut().push_str(&region.placeholder());
            segments.push(Segment { start, end: text.len(), line: next, region: Some(region) });
            next = region.end + 1;
        }
        Para { line: id, next, text, segments }
    }

    fn layout(&mut self, from: usize) {
        let mut id = from;
        let mut rows = std::mem::take(&mut self.rows);
        let mut widest = self.widest;
        while id < self.end_line() {
            let para = self.para(id);
            if self.wrap > 0 {
                wrap(&para, self.wrap, &mut rows);
            } else {
                rows.push_back(Row { line: id, from: 0, to: para.text.len() });
                widest = widest.max(length(&para.text));
            }
            id = para.next;
        }
        self.rows = rows;
        self.widest = widest;
    }

    pub fn set_wrap(&mut self, columns: i32) {
        if columns != self.wrap {
            self.wrap = columns;
            self.relayout();
        }
    }

    fn relayout(&mut self) {
        self.version += 1;
        self.widest = 0;
        self.rows.clear();
        self.layout(self.base);
    }

    // ---- 位置 ----

    /// 位置所在的屏幕行，在折叠区域内时是占位文字所在的行。
    pub fn row_of(&self, pos: Pos) -> i32 {
        if pos.line >= self.end_line() {
            return self.row_count();
        }
        let mut low = self.rows.partition_point(|row| row.line <= pos.line).saturating_sub(1);
        if self.rows.get(low).is_some_and(|row| row.line == pos.line) {
            while low > 0 && self.rows[low - 1].line == pos.line && self.rows[low].from > pos.column {
                low -= 1;
            }
        }
        low as i32
    }

    /// 屏幕行中第 `column` 列对应的位置，超出行尾时为行尾。
    pub fn position(&self, row: i32, column: i32) -> Pos {
        if row >= self.row_count() {
            return Pos::new(self.end_line(), 0);
        }
        let row = self.row(row);
        let para = self.para(row.line);
        para.position(para.offset(&row, column))
    }

    /// 位置在屏幕行中的列。
    pub fn column_of(&self, pos: Pos, row: i32) -> i32 {
        if row >= self.row_count() {
            return 0;
        }
        let row = self.row(row);
        let para = self.para(row.line);
        let mut target = row.to;
        for segment in para.segments.iter().filter(|segment| segment.line == pos.line) {
            target = segment.start + if segment.region.is_some() { 0 } else { pos.column };
        }
        width::of(para.text.get(row.from..target.min(row.to)).unwrap_or_default())
    }

    pub fn clamp(&self, pos: Pos) -> Pos {
        if pos.line < self.base {
            Pos::new(self.base, 0)
        } else if pos.line >= self.end_line() {
            Pos::new(self.end_line(), 0)
        } else {
            Pos::new(pos.line, pos.column.min(self.line(pos.line).text.len()))
        }
    }

    /// 两个位置之间的原文，包括被折叠的内容。
    pub fn text(&self, from: Pos, to: Pos) -> String {
        let mut out = String::new();
        for id in from.line.max(self.base)..(to.line + 1).min(self.end_line()) {
            let text = &self.line(id).text;
            let start = if id == from.line { from.column.min(text.len()) } else { 0 };
            let end = if id == to.line { to.column.min(text.len()) } else { text.len() };
            out.push_str(text.get(start..end).unwrap_or_default());
            if id < to.line {
                out.push('\n');
            }
        }
        stack_traces::without_markers(&out)
    }
}

/// 优先在空白处断行。
fn wrap(para: &Para, columns: i32, rows: &mut VecDeque<Row>) {
    let text = &para.text;
    let mut from = 0;
    let mut column = 0;
    let mut space = None;
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let width = width::at(c, column);
        if column + width > columns && i > from {
            let to = space.unwrap_or(i);
            rows.push_back(Row { line: para.line, from, to });
            from = to;
            i = to;
            column = 0;
            space = None;
            continue;
        }
        column += width;
        i += c.len_utf8();
        if c == ' ' || c == '\t' {
            space = Some(i);
        }
    }
    rows.push_back(Row { line: para.line, from, to: text.len() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logcat::message::LogLevel;
    use crate::logcat::message::fixtures::message;

    fn append(document: &mut Document, text: &str, soft_wrap: bool) {
        document.append(&[Arc::new(message(LogLevel::Info, "T", "a", text))], &Format::standard(), soft_wrap);
    }

    fn document(text: &str) -> Document {
        let mut document = Document::default();
        append(&mut document, text, false);
        document
    }

    fn rows(document: &Document) -> Vec<String> {
        let rows = (0..document.row_count()).map(|index| document.row(index));
        rows.map(|row| document.para(row.line).text[row.from..row.to].to_owned()).collect()
    }

    #[test]
    fn folds_internal_frames() {
        let mut document = document(concat!(
            "E\n\tat com.example.A.a(A.java:1)\n\tat java.lang.reflect.Method.invoke(Native Method)\n",
            "\tat java.lang.reflect.Method.invoke(Method.java:1)\n\tat com.example.B.b(B.java:2)"
        ));
        assert_eq!(document.row_count(), 3);
        assert!(rows(&document)[1].ends_with("(A.java:1) <2 internal lines>"));
        document.reveal(3);
        assert_eq!(document.row_count(), 5);
        append(&mut document, "next", false);
        assert_eq!(document.row_count(), 6);
    }

    #[test]
    fn wraps_and_trims() {
        let mut document = document("0123456789中文abc");
        document.set_wrap(100);
        let wrapped = rows(&document);
        assert!(wrapped.len() > 1 && wrapped.iter().all(|row| width::of(row) <= 100));
        assert!(wrapped.concat().ends_with("0123456789中文abc"));
        for row in 0..document.row_count() {
            let pos = document.position(row, 3);
            assert_eq!((document.row_of(pos), document.column_of(pos, row)), (row, 3));
        }
        let before = document.end_line();
        for i in 0..50 {
            append(&mut document, &format!("line {i}"), true);
        }
        document.trim(2000);
        assert!(document.first_line() > 0);
        assert_eq!(document.end_line(), before + 50);
        assert_eq!(document.row(0).line, document.first_line());
        document.line(document.first_line());
    }
}
