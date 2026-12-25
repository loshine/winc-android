//! 把运行应用写进 Winc 的运行配置（项目的 `.winc/run.json`），用它的运行按钮与快捷键启动。
//!
//! 该文件可能由用户编写，允许有注释与末尾的逗号，因此只改动自己的一项，其余原样保留。

use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;

use crate::context::Context;
use crate::gradle;
use crate::json::{self, Value};
use crate::util::write_atomically;

use super::detected;
use super::launch::is_link;

const FILE: &str = ".winc/run.json";

/// 子命令 `add-run-configuration`。选项 `--variant` 见 [`gradle::Variant::id`]，为空时使用由 [`super::select`] 记住的。
/// 选项 `--launcher` 是插件中启动脚本所在的目录，其余选项原样写入配置。
pub fn add(context: &Context) -> Result<String, String> {
    let gradle = gradle::find(context)?;
    let variant = gradle::chosen_variant(context);
    let name = match variant.rsplit_once(':') {
        Some((module, name)) => {
            let module = gradle.title(if module.is_empty() { ":" } else { module });
            format!("{module} {name}{}", suffix(context.option("--launch")))
        }
        None => format!("Android App{}", suffix(context.option("--launch"))),
    };
    let entry = Value::object([
        ("name", (&name).into()),
        ("command", if cfg!(windows) { "powershell" } else { "sh" }.into()),
        ("args", arguments(context, variant).iter().collect()),
    ]);
    let file = context.root.join(FILE);
    // 可能是指向别处的符号链接，修改真正的文件。
    let file = file.canonicalize().unwrap_or(file);
    let failed = |e: String| format!("{FILE} was not changed - {e}");
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => new_file(&context.root).map_err(failed)?,
        Err(e) => return Err(failed(e.to_string())),
    };
    let (text, replaced) = put(&text, &name, &entry).map_err(failed)?;
    write_atomically(&file, &text).map_err(|e| failed(e.to_string()))?;
    let done = if replaced { format!("Updated “{name}” in") } else { format!("Added “{name}” to") };
    Ok(format!("{done} {FILE}. Choose it in the run menu of the terminal panel."))
}

/// 该文件不存在时的内容，见 [`detected`]。
fn new_file(root: &Path) -> Result<String, String> {
    detected::commands(root).iter().try_fold(String::from("{}\n"), |text, (name, command)| {
        let entry = Value::object([("name", name.into()), ("command", command.into()), ("args", Value::Array(Vec::new()))]);
        put(&text, name, &entry).map(|(text, _)| text)
    })
}

/// 使启动不同内容的配置名称不同，不互相替换。不同的包中可能有同名的界面，因此保留完整的写法。
fn suffix(launch: &str) -> String {
    let name = if is_link(launch) { launch } else { launch.trim_start_matches('.') };
    if name.is_empty() { String::new() } else { format!(" - {name}") }
}

fn arguments(context: &Context, variant: &str) -> Vec<String> {
    let launcher = Path::new(context.option("--launcher"));
    let path = |name: &str| launcher.join(name).to_string_lossy().into_owned();
    let mut arguments: Vec<String> = Vec::new();
    if cfg!(windows) {
        arguments.extend(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"].map(str::to_owned));
        arguments.push(path("launch.ps1"));
    } else {
        arguments.push(path("launch.sh"));
    }
    arguments.extend([path("checksums.txt"), String::from("run")]);
    // 用绝对路径：经符号链接打开项目时，由工作目录得到的路径不同，会找不到已选择的设备。
    arguments.extend([String::from("--project"), context.root.to_string_lossy().into_owned()]);
    let others = ["--sdk", "--application-id", "--logcat"].map(|name| (name, context.option(name)));
    for (name, value) in std::iter::once(("--variant", variant)).chain(others) {
        if !value.is_empty() {
            arguments.extend([name.to_owned(), value.to_owned()]);
        }
    }
    // 这些值可能以 `--` 开头。
    for name in ["--launch", "--launch-flags", "--install-flags"] {
        let value = context.option(name);
        if !value.is_empty() {
            arguments.push(format!("{name}={value}"));
        }
    }
    arguments
}

/// 替换同名的配置，没有时加在最后。返回新的内容，以及是否替换了已有的。
fn put(text: &str, name: &str, entry: &Value) -> Result<(String, bool), String> {
    const KEY: &str = "configurations";
    let (plain, commas) = without_comments(text);
    let root = json::parse(&plain).map_err(|e| e.to_string())?;
    if !matches!(root, Value::Object(_)) {
        return Err(String::from("it does not contain an object"));
    }
    let entry = entry.to_string().replace('\n', "\n    ");
    let start = plain.find('{').unwrap_or_default();
    let members = children(&plain, start);
    let Some((_, list)) = members.iter().rfind(|(key, _)| key == KEY) else {
        let comma = if members.is_empty() { "" } else { "," };
        let rest = &text[start + 1..];
        let end = if members.is_empty() && rest.starts_with('}') { "\n" } else { "" };
        return Ok((format!("{}\n  \"{KEY}\": [\n    {entry}\n  ]{comma}{end}{rest}", &text[..=start]), false));
    };
    if !matches!(root.get(KEY), Value::Array(_)) {
        return Err(format!("“{KEY}” is not a list"));
    }
    let items = children(&plain, list.start);
    // 名称重复时 Winc 使用第一个。
    let same = root.get(KEY).items().iter().position(|item| item.get("name").as_str() == Some(name));
    if let Some((_, item)) = same.and_then(|i| items.get(i)) {
        return Ok((format!("{}{entry}{}", &text[..item.start], &text[item.end..]), true));
    }
    let close = list.end - 1;
    let last = items.last().map_or(list.start + 1, |(_, item)| item.end);
    let comma = if items.is_empty() || commas.iter().any(|comma| (last..close).contains(comma)) { "" } else { "," };
    Ok((format!("{}{comma}{}\n    {entry}\n  {}", &text[..last], text[last..close].trim_end(), &text[close..]), false))
}

/// 把注释与末尾多余的逗号换成空格，其余的位置不变。同时返回这些逗号的位置。
fn without_comments(text: &str) -> (String, Vec<usize>) {
    let mut bytes = text.as_bytes().to_vec();
    let mut commas = Vec::new();
    let mut comma = None;
    let mut i = 0;
    while i < bytes.len() {
        let rest = &bytes[i..];
        let find = |end: &[u8]| rest.windows(end.len()).skip(2).position(|part| part == end).map_or(rest.len(), |at| at + 2);
        let blank = match rest {
            [b'/', b'/', ..] => find(b"\n"),
            [b'/', b'*', ..] => (find(b"*/") + 2).min(rest.len()),
            [0xEF, 0xBB, 0xBF, ..] if i == 0 => 3,
            _ => 0,
        };
        if blank > 0 {
            for byte in &mut bytes[i..i + blank] {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
            i += blank;
            continue;
        }
        match bytes[i] {
            b'"' => {
                comma = None;
                i = string_end(&bytes, i);
                continue;
            }
            b',' => comma = Some(i),
            b']' | b'}' => commas.extend(comma.take()),
            byte if byte.is_ascii_whitespace() => {}
            _ => comma = None,
        }
        i += 1;
    }
    for comma in &commas {
        bytes[*comma] = b' ';
    }
    (String::from_utf8_lossy(&bytes).into_owned(), commas)
}

/// 从 `start` 的引号开始的字符串之后的位置。
fn string_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() && bytes[i] != b'"' {
        i += if bytes[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(bytes.len())
}

/// 从 `start` 的括号开始的对象或数组中，各个值的键与位置，数组的键为空。`text` 须为有效的 JSON。
fn children(text: &str, start: usize) -> Vec<(String, Range<usize>)> {
    let bytes = text.as_bytes();
    let mut children = Vec::new();
    let (mut depth, mut i) = (0, start);
    let (mut key, mut value) = (String::new(), None);
    while i < bytes.len() {
        let end = if bytes[i] == b'"' { string_end(bytes, i) } else { i + 1 };
        match bytes[i] {
            b':' if depth == 1 => {
                key = value
                    .take()
                    .and_then(|key: Range<usize>| json::parse(&text[key]).ok()?.as_str().map(str::to_owned))
                    .unwrap_or_default();
            }
            b',' if depth == 1 => children.extend(value.take().map(|value| (std::mem::take(&mut key), value))),
            b']' | b'}' if depth == 1 => {
                children.extend(value.take().map(|value| (std::mem::take(&mut key), value)));
                break;
            }
            byte if byte.is_ascii_whitespace() => {}
            byte => {
                if depth > 0 {
                    value = Some(value.map_or(i, |value: Range<usize>| value.start)..end);
                }
                match byte {
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' => depth -= 1,
                    _ => {}
                }
            }
        }
        i = end;
    }
    children
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Value {
        Value::object([("name", name.into()), ("command", "sh".into())])
    }

    /// 结果去掉注释后仍须有效，返回其中的名称。
    fn names(text: &str) -> Vec<String> {
        let value = json::parse(&without_comments(text).0).unwrap();
        value.get("configurations").items().iter().map(|item| item.get("name").as_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn names_what_is_launched() {
        assert_eq!(
            ["", ".ui.Main", "com.a/.Main", "Main", "app://a.b/c"].map(suffix),
            ["", " - ui.Main", " - com.a/.Main", " - Main", " - app://a.b/c"]
        );
    }

    #[test]
    fn creates_configurations() {
        let expected = "{\n  \"configurations\": [\n    {\n      \"name\": \"a\",\n      \"command\": \"sh\"\n    }\n  ]\n}\n";
        assert_eq!(put("{}\n", "a", &entry("a")).unwrap(), (expected.to_owned(), false));
        for text in ["{ }", "{\"configurations\": []}", "{\n  \"debug\": [{\"name\": \"x\"}], // 调试\n}", "\u{feff}{ /* } */ }"] {
            let (text, replaced) = put(text, "a", &entry("a")).unwrap();
            assert!(!replaced && names(&text) == ["a"], "{text}");
        }
    }

    #[test]
    fn keeps_other_content() {
        let text = "// 说明 {\n{\n  \"configurations\": [\n    {\n      \"name\": \"dev, ]\", // 开发 [\n      \"args\": [\"a\\\"}\", \"//\"],\n    }, /* 最后 */\n  ],\n  \"debug\": []\n}\n";
        let (added, _) = put(text, "a", &entry("a")).unwrap();
        assert_eq!(names(&added), ["dev, ]", "a"]);
        let start = text.find("\n  ],").unwrap();
        assert!(added.starts_with(&text[..start]) && added.ends_with(&text[start..]), "{added}");

        // 再次加入时替换，不影响前后的内容。
        let again = put(&added, "a", &Value::object([("name", "a".into()), ("command", "x".into())])).unwrap();
        assert_eq!(again, (added.replace("\"sh\"", "\"x\""), true));

        let (added, _) = put("{\"configurations\": [{\"name\": \"b\"} // 注释\n]}", "a", &entry("a")).unwrap();
        assert_eq!(names(&added), ["b", "a"]);
        assert!(added.contains("{\"name\": \"b\"}, // 注释\n"), "{added}");
    }

    #[test]
    fn rejects_invalid_files() {
        for text in ["", "[]", "{\"configurations\": {}}", "{\"configurations\": [}", "{ /* 没有结束"] {
            assert!(put(text, "a", &entry("a")).is_err(), "{text}");
        }
    }
}
