//! 消息正文中的 JSON 或 XML。

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use roxmltree::{Document, Node, NodeType};

use crate::json;

pub struct Embedded {
    pub language: &'static str,
    /// 已重新排版。
    pub text: String,
}

impl Embedded {
    pub fn find(message: &str) -> Option<Self> {
        if let Some(value) = between(message, '{', '}').and_then(|text| json::parse(text).ok()) {
            return Some(Self { language: "JSON", text: format!("{value}\n") });
        }
        format_xml(between(message, '<', '>')?).map(|text| Self { language: "XML", text })
    }

    /// 写入新文件，名称依次为 `logcat.json`、`logcat_1.json`……
    pub fn save(&self, folder: &Path) -> io::Result<PathBuf> {
        fs::create_dir_all(folder)?;
        let extension = self.language.to_lowercase();
        let mut name = format!("logcat.{extension}");
        for i in 1.. {
            let file = folder.join(&name);
            match OpenOptions::new().write(true).create_new(true).open(&file) {
                Ok(mut out) => {
                    out.write_all(self.text.as_bytes())?;
                    return Ok(file);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => name = format!("logcat_{i}.{extension}"),
                Err(e) => return Err(e),
            }
        }
        unreachable!("编号没有上限")
    }
}

fn between(text: &str, start: char, end: char) -> Option<&str> {
    let from = text.find(start)?;
    let to = text.rfind(end)?;
    (to > from).then(|| &text[from..=to])
}

/// 无效时返回 `None`。日志内容不受信任，不接受 DTD。
fn format_xml(xml: &str) -> Option<String> {
    let document = Document::parse(xml).ok()?;
    let mut out = String::new();
    if xml.starts_with("<?xml") {
        out.push_str(&xml[..xml.find("?>")? + 2]);
        out.push('\n');
    }
    for node in document.root().children() {
        write_node(&node, xml, 0, &mut out);
    }
    Some(out)
}

/// 除只含文字的元素外，每个节点各占一行，标签与文字保持原来的写法。
fn write_node(node: &Node, xml: &str, depth: usize, out: &mut String) {
    let source = &xml[node.range()];
    let indent = "    ".repeat(depth);
    if node.node_type() != NodeType::Element {
        if !source.trim().is_empty() {
            out.push_str(&format!("{indent}{}\n", source.trim()));
        }
        return;
    }
    let children: Vec<_> = node.children().filter(|child| !(child.is_text() && xml[child.range()].trim().is_empty())).collect();
    let (Some(first), Some(last)) = (children.first(), children.last()) else {
        let inline = !source.contains('\n');
        let start = &source[..start_tag_length(source)];
        out.push_str(&format!("{indent}{}\n", if inline { source } else { start }));
        if !inline && !start.ends_with("/>") {
            out.push_str(&format!("{indent}{}\n", &source[source.rfind("</").unwrap_or(0)..]));
        }
        return;
    };
    if children.iter().all(Node::is_text) {
        out.push_str(&format!("{indent}{source}\n"));
        return;
    }
    let offset = node.range().start;
    out.push_str(&format!("{indent}{}\n", xml[offset..first.range().start].trim_end()));
    for child in &children {
        write_node(child, xml, depth + 1, out);
    }
    out.push_str(&format!("{indent}{}\n", xml[last.range().end..node.range().end].trim_start()));
}

/// 开始标签的长度，忽略属性值中的 `>`。
fn start_tag_length(source: &str) -> usize {
    let mut quote = None;
    for (i, c) in source.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            (None, '>') => return i + 1,
            _ => {}
        }
    }
    source.len()
}
