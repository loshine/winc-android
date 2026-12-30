//! 把日志行画到屏幕上。

use crate::logcat::document::{Document, Pos, Segment};
use crate::logcat::links;
use crate::project::Project;
use crate::ui::screen::{self, Screen};
use crate::ui::theme::{self, Color, Theme};
use crate::ui::width;

/// 查找结果，位于一行之内。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Match {
    pub line: usize,
    pub from: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct LogPainter {
    /// 选区，没有时二者相同。
    pub selection: (Pos, Pos),
    /// 按位置排列。
    pub matches: Vec<Match>,
    pub current_match: Option<Match>,
    /// 段落中每个字节的颜色与样式。
    fore: Vec<Color>,
    back: Vec<Color>,
    style: Vec<u8>,
}

/// 要画的区域：从 `(x, y)` 起 `width` 列，内容向左滚动 `scroll` 列。
#[derive(Clone, Copy)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub scroll: i32,
}

impl LogPainter {
    /// `project` 用于识别源文件链接，为 `None` 时不识别。
    pub fn draw(&mut self, screen: &mut Screen, theme: &Theme, document: &Document, row: i32, project: Option<&Project>, place: Place) {
        let Place { x, y, width, scroll } = place;
        let row = document.row(row);
        let para = document.para(row.line);
        let size = para.text.len();
        self.fore.clear();
        self.fore.resize(size, theme::DEFAULT);
        self.back.clear();
        self.back.resize(size, theme::DEFAULT);
        self.style.clear();
        self.style.resize(size, 0);
        for segment in &para.segments {
            self.color_segment(theme, document, segment, project);
        }
        let mut column = 0;
        screen.clip(x + width);
        for (i, c) in para.text[row.from..row.to].char_indices() {
            if column - scroll >= width {
                break;
            }
            let i = row.from + i;
            let w = width::at(c, column);
            if column >= scroll {
                if c == '\t' {
                    screen.fill(x + column - scroll, y, w.min(width - column + scroll), 1, self.back[i]);
                } else {
                    screen.put_char(x + column - scroll, y, c, self.fore[i], self.back[i], self.style[i]);
                }
            } else if column + w > scroll {
                // 左侧只露出一部分的宽字符或制表符。
                screen.fill(x, y, column + w - scroll, 1, self.back[i]);
            }
            column += w;
        }
        // 选区包含换行时，把行尾之后的一格也标出来。
        let end = Pos::new(para.next - 1, usize::MAX);
        if row.to == size && self.is_selected(end) && (0..width).contains(&(column - scroll)) {
            screen.fill(x + column - scroll, y, 1, 1, theme.text_selection);
        }
        screen.clip(screen.width);
    }

    fn is_selected(&self, pos: Pos) -> bool {
        self.selection.0 <= pos && pos < self.selection.1
    }

    fn color_segment(&mut self, theme: &Theme, document: &Document, segment: &Segment, project: Option<&Project>) {
        let fore = &mut self.fore[segment.start..segment.end];
        let back = &mut self.back[segment.start..segment.end];
        if segment.region.is_some() {
            let at = Pos::new(segment.line, 0);
            let selected = self.selection.0 <= at && at < self.selection.1;
            fore.fill(theme.fold_text);
            back.fill(if selected { theme.text_selection } else { theme.fold_back });
            return;
        }
        let line = document.line(segment.line);
        match &line.message {
            None => fore.fill(theme.user_input),
            Some(message) => {
                if let Some(level) = message.level.map(|level| level as usize) {
                    fore[line.body..].fill(theme.message[level]);
                    if let Some(header) = &line.header {
                        if let Some(tag) = header.tag.filter(|_| header.tag_color) {
                            fore[tag.start..tag.end].fill(theme.tag(&message.tag));
                        }
                        if let Some(badge) = header.level {
                            fore[badge..badge + 3].fill(theme.level_text[level]);
                            back[badge..badge + 3].fill(theme.level_back[level]);
                        }
                    }
                }
            }
        }
        if let Some(project) = project {
            for link in links::find(&line.text, project) {
                fore[link.from..link.to].fill(theme.link);
                self.style[segment.start + link.from..segment.start + link.to].fill(screen::UNDERLINE);
            }
        }
        let first = self.matches.partition_point(|found| found.line < segment.line);
        for found in self.matches[first..].iter().take_while(|found| found.line == segment.line) {
            let color = if Some(*found) == self.current_match { theme.current_match } else { theme.matched };
            if let Some(range) = back.get_mut(found.from..found.to) {
                range.fill(color);
            }
        }
        let (start, end) = self.selection;
        if start != end && start.line <= segment.line && segment.line <= end.line {
            let length = back.len();
            let from = if start.line < segment.line { 0 } else { start.column.min(length) };
            let to = if end.line > segment.line { length } else { end.column.min(length) };
            if from < to {
                back[from..to].fill(theme.text_selection);
            }
        }
    }
}
