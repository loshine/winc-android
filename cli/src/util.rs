//! 各模块共用的小工具。

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 编译一次并重复使用的正则。
macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($pattern).expect("内置的正则有效"));
        &*REGEX
    }};
}
pub(crate) use regex;

/// 四舍五入，恰为一半时向正无穷取整，使相邻区域的边界始终对齐。
pub fn round(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

/// 字符数。缓冲区大小按它计算，因此中文与英文占用相同。
pub fn length(text: &str) -> usize {
    if text.is_ascii() { text.len() } else { text.encode_utf16().count() }
}

/// 稳定的字符串哈希，用于项目状态的文件名与标签颜色。
pub fn hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| hash.wrapping_mul(31).wrapping_add(i32::from(unit)))
}

/// 用来区分项目等的摘要，不同的文字实际上不会相同，也不随版本变化（FNV-1a）。
pub fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

/// 启动后台线程，不等待它结束。
pub fn spawn(name: &str, body: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.to_owned()).spawn(body) {
        crate::log::warn(format_args!("Failed to start thread {name}"), e);
    }
}

/// 每项一个线程，同时执行，按原来的顺序返回结果。
pub fn in_parallel<T: Send, R: Send>(items: Vec<T>, run: impl Fn(T) -> R + Sync) -> Vec<R> {
    let run = &run;
    std::thread::scope(|scope| {
        let threads: Vec<_> = items.into_iter().map(|item| scope.spawn(move || run(item))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// 使 shell 原样传递。
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// 当前时间，自纪元起的毫秒数。
pub fn now_millis() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64)
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// Linux 的用户配置目录。
pub fn config_home() -> PathBuf {
    env("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from)
}

/// 读取环境变量，未设置或为空时返回 `None`。
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// 绝对路径，去掉其中的 `.` 与 `..`，不访问文件系统。
pub fn absolute(path: &Path) -> PathBuf {
    let full = if path.as_os_str().is_empty() {
        std::env::current_dir().unwrap_or_default()
    } else {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for part in full.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// 文件名，没有时为空串。
pub fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// 是否是字母或十进制数字，决定单词的边界。
pub fn is_letter_or_digit(c: char) -> bool {
    use unicode_general_category::GeneralCategory as Category;
    if c.is_ascii() {
        return c.is_ascii_alphanumeric();
    }
    matches!(
        unicode_general_category::get_general_category(c),
        Category::UppercaseLetter
            | Category::LowercaseLetter
            | Category::TitlecaseLetter
            | Category::ModifierLetter
            | Category::OtherLetter
            | Category::DecimalNumber
    )
}

/// 忽略大小写比较时的代表字符，只使用一对一的大小写映射。
fn fold(c: char) -> char {
    fn single(c: char, mut mapped: impl Iterator<Item = char>) -> char {
        match (mapped.next(), mapped.next()) {
            (Some(one), None) => one,
            _ => c,
        }
    }
    let upper = single(c, c.to_uppercase());
    single(upper, upper.to_lowercase())
}

pub fn equals_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() { a.eq_ignore_ascii_case(b) } else { a.chars().map(fold).eq(b.chars().map(fold)) }
}

/// 预先处理好的子串，用于在大量文字中查找。
pub struct Needle {
    text: String,
    match_case: bool,
    folded: Vec<char>,
}

impl Needle {
    pub fn new(text: &str, match_case: bool) -> Self {
        Self { text: text.to_owned(), match_case, folded: text.chars().map(fold).collect() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_in(&self, text: &str) -> bool {
        if self.match_case || self.text.is_empty() {
            return text.contains(&self.text);
        }
        if text.is_ascii() {
            let part = self.text.as_bytes();
            let first = part[0].to_ascii_lowercase();
            return text.len() >= part.len()
                && text
                    .as_bytes()
                    .windows(part.len())
                    .any(|window| window[0].to_ascii_lowercase() == first && window.eq_ignore_ascii_case(part));
        }
        text.char_indices().any(|(at, _)| {
            let mut rest = text[at..].chars().map(fold);
            self.folded.iter().all(|&c| rest.next() == Some(c))
        })
    }
}

/// 遍历目录中的文件，不跟随符号链接，跳过无法读取的目录。
pub fn walk(folder: &Path, depth: usize, skipped: &dyn Fn(&str) -> bool, visit: &mut dyn FnMut(&Path, &str)) {
    if depth == 0 {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            visit(&entry.path(), &name);
        } else if !skipped(&name) {
            walk(&entry.path(), depth - 1, skipped, visit);
        }
    }
}

/// 先写临时文件再替换，避免其他进程读到写了一半的内容。已有的文件保留原来的权限。
pub fn write_atomically(file: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    let result = write_like(&temp, text, file).and_then(|()| fs::rename(&temp, file));
    if result.is_err() {
        // 临时文件可能没有创建成功，删除失败时没有别的事可做。
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 写入 `temp`，在 Unix 上使用 `file` 的权限，它可能不允许其他用户读取。
fn write_like(temp: &Path, text: &str, file: &Path) -> io::Result<()> {
    let mut temp = fs::File::create(temp)?;
    #[cfg(unix)]
    if let Ok(existing) = fs::metadata(file) {
        temp.set_permissions(existing.permissions())?;
    }
    #[cfg(not(unix))]
    let _ = file;
    io::Write::write_all(&mut temp, text.as_bytes())
}

/// 保存状态、缓存与日志的目录，由所有项目共用。
pub fn data_folder() -> PathBuf {
    if let Some(folder) = env("WINC_ANDROID_HOME") {
        return PathBuf::from(folder);
    }
    let base = if cfg!(windows) {
        env("APPDATA").map_or_else(home, PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else {
        config_home()
    };
    base.join("winc-android")
}
