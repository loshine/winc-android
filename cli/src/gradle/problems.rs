//! 从 Gradle 的输出中找出错误所在的文件与行，整理成统一的格式，供 Winc 在终端中跳转到源码。
//!
//! Winc 只能逐行匹配，而各个工具的写法不同：Kotlin 的路径经过编码，合并 Manifest 的说明在下一行，
//! 资源的位置是 Android Gradle 插件内部的名称，要查它的记录才能得到源文件。

use std::cell::OnceCell;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::json;
use crate::util::walk;

use super::{DEPTH, is_script, summary, walk_project, went_wrong};

/// 最多列出的数量，其余的通常由前面的引起。
const MAX: usize = 100;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Problem {
    pub file: PathBuf,
    /// 行与列从 1 开始。
    pub line: usize,
    pub column: Option<usize>,
    pub message: String,
}

/// 格式须与 plugin.json 中的 `problemPatterns` 一致。
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "error: {}:{}:", self.file.display(), self.line)?;
        if let Some(column) = self.column {
            write!(f, "{column}:")?;
        }
        write!(f, " {}", self.message)
    }
}

/// 每行一个错误，没有时为空。`folder` 中的文件显示为相对路径。
pub fn list(output: &str, sources: &Sources, folder: &Path) -> String {
    let folder = folder.canonicalize().unwrap_or_else(|_| folder.to_owned());
    let problems = find(output, sources);
    let mut text = String::new();
    for problem in problems.iter().take(MAX) {
        let file = problem.file.canonicalize().unwrap_or_else(|_| problem.file.clone());
        let file = file.strip_prefix(&folder).map_or_else(|_| problem.file.clone(), Path::to_owned);
        text += &format!("{}\n", Problem { file, ..problem.clone() });
    }
    if problems.len() > MAX {
        text += &format!("{} more errors are not listed.\n", problems.len() - MAX);
    }
    text
}

struct Patterns {
    kotlin: Regex,
    crash: Regex,
    agp: Regex,
    manifest: Regex,
    compiler: Regex,
    resource: Regex,
    xml: Regex,
    xml_message: Regex,
    fatal: Regex,
    parse: Regex,
    unplaced: Regex,
    duplicate: Regex,
    groovy: Regex,
    script: Regex,
    task: Regex,
    sax: Regex,
    error: Regex,
    warning: Regex,
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let regex = |pattern: &str| Regex::new(&pattern.replace("FILE", r"((?:[A-Za-z]:)?[/\\].+?\.\w+)")).unwrap();
    Patterns {
        // e: file:///a/B.kt:3:16 说明；构建脚本在列后有冒号；旧版本为 e: /a/B.kt: (3, 16): 说明；KSP 在前面有 [ksp]
        kotlin: regex(r"^e: (?:\[[^\]]+\] )?(file://)?FILE:(?:(\d+)(?::(\d+))?:?| \((\d+), (\d+)\):) (.+)$"),
        // e: org.jetbrains.kotlin.util.FileAnalysisException: While analysing /a/B.kt:3:5: 说明
        crash: regex(r"^e: .*?While analysing (?:file://)?FILE:(\d+):(\d+): (.+)$"),
        // ERROR: /a/b.xml:2:3-61: AAPT: error: 说明，位置可能缺少
        agp: regex(r"^ERROR: ?FILE:(?:(\d+)(?::(\d+))?(?:-[\d:]*\d)?:)? (.+)$"),
        // /a/AndroidManifest.xml:5:5-58 Error:，说明在下一行
        manifest: regex(r"^FILE:(\d+):(\d+)(?:-[\d:]*\d)? Error:$"),
        // /a/B.java:3: error: 说明，C/C++ 与 Lint 相同；资源的编译错误没有 error
        compiler: regex(r"^(?:C/C\+\+: )?FILE:(\d+)(?::(\d+))?: (.+)$"),
        // com.demo.app-main-5:/layout/a.xml:4: error: 说明
        resource: regex(r"^([\w.-]+):/(\S.*?):(\d+): error: (.+)$"),
        // 说明在下一行
        xml: regex(r"Failed to compile resource file: FILE: .*\[row,col\]:\[(\d+),(\d+)\]"),
        xml_message: regex(r"^Message: (.+?)(?:\)\. Check logs.*)?$"),
        // [Fatal Error] a.xml:3:3: 说明，之后才有完整的路径，可能是中间结果
        fatal: regex(r"^\[Fatal Error\] ([^:]+):(\d+):(\d+): (.+)$"),
        parse: regex(r"Failed to parse XML file '(.+)'$"),
        // /a/b.xml: 说明
        unplaced: regex(r"^((?:[A-Za-z]:)?[/\\].+?\.xml): (.+)$"),
        duplicate: regex(r"^Found item [^/]+/(\S+) more than one time"),
        // build file '/a/build.gradle': 3: 说明 @ line 3, column 5.
        groovy: regex(r"^\S.*? '(.+)': (\d+): (.+?) @ line \d+, column (\d+)\.$"),
        // Build file '/a/build.gradle' line: 3
        script: regex(r"^\w[\w ]*? '(.+)' line: (\d+)$"),
        task: regex(r"^Execution failed for task '(:.*?):?([^:']+)'"),
        sax: regex(r"SAXParseException; (?:systemId: file:([^;]+); )?lineNumber: (\d+); columnNumber: (\d+); (.+)$"),
        error: regex(r"^(?i:(?:fatal )?error): "),
        // javac 的说明使用系统的语言
        warning: regex(r"^(?i:warning|note|information|警告|注|Warnung|Hinweis|ノート)[::] ?"),
    }
});

fn find(output: &str, sources: &Sources) -> Vec<Problem> {
    let raw: Vec<_> = output.lines().map(str::trim_end).collect();
    let lines: Vec<_> = raw.iter().map(|line| line.trim_start()).collect();
    let next = |i: usize| lines[i + 1..].iter().find(|line| !line.is_empty()).copied().unwrap_or_default();
    let number = |text: &str| text.parse::<usize>().unwrap_or(1).max(1);
    let p = &*PATTERNS;

    let mut problems: Vec<Problem> = Vec::new();
    let mut known = HashSet::new();
    let mut add = |file: PathBuf, line: usize, column: Option<usize>, message: &str| {
        let (file, line, column) = sources.unmerge(&file, line).map_or((file, line, column), |(file, line)| (file, line, None));
        // Gradle 在最后再次列出部分错误。
        if known.insert((file.clone(), line, message.to_owned())) {
            problems.push(Problem { file, line, column, message: message.to_owned() });
        }
    };
    // 构建脚本出错的位置与说明。通常编译器也会指出，此时不重复。
    let mut scripts = Vec::new();
    let mut task = None;
    let mut fatal = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(found) = p.kotlin.captures(line) {
            let file = if found.get(1).is_some() { decode(&found[2]) } else { found[2].to_owned() };
            let at = |a, b| found.get(a).or_else(|| found.get(b)).map(|text| number(text.as_str()));
            add(file.into(), at(3, 5).unwrap_or(1), at(4, 6), &p.error.replace(&found[7], ""));
        } else if let Some(found) = p.crash.captures(line) {
            add(found[1].into(), number(&found[2]), Some(number(&found[3])), &format!("The Kotlin compiler crashed: {}", &found[4]));
        } else if let Some(found) = p.agp.captures(line) {
            let message = found[4].trim_start_matches("AAPT: ").trim_start_matches("Resource and asset merger: ");
            let at = |group| found.get(group).map(|text| number(text.as_str()));
            let message = p.error.replace(message, "");
            add(found[1].into(), at(2).unwrap_or_else(|| repeated(Path::new(&found[1]), &message)), at(3), &message);
        } else if let Some(found) = p.manifest.captures(line) {
            add(found[1].into(), number(&found[2]), Some(number(&found[3])), next(i));
        } else if let Some(found) = p.compiler.captures(line) {
            let is = |extension: &str| found[1].ends_with(extension);
            let text = &found[4];
            let message = match p.error.find(text) {
                _ if p.warning.is_match(text) => continue,
                Some(prefix) => &text[prefix.end()..],
                None if is(".java") => text.split_once(": ").map_or(text, |(_, message)| message),
                None if is(".xml") => text,
                None => continue,
            };
            let (mut column, mut message) = (found.get(3).map(|text| number(text.as_str())), message.to_owned());
            if is(".java") && column.is_none() {
                let (caret, detail) = java_details(&raw[i + 1..]);
                column = caret;
                if let Some(detail) = detail {
                    message += &format!(" ({detail})");
                }
            }
            add(found[1].into(), number(&found[2]), column, &message);
        } else if let Some(found) = p.resource.captures(line) {
            if let Some((file, line)) = sources.locate(&found[1], &found[2], number(&found[3])) {
                add(file, line, None, &found[4]);
            }
        } else if let Some(found) = p.xml.captures(line) {
            let message = p.xml_message.captures(next(i)).map_or("Invalid XML".into(), |found| found[1].to_owned());
            add(found[1].into(), number(&found[2]), Some(number(&found[3])), &message);
        } else if let Some(found) = p.fatal.captures(line) {
            fatal.push((found[1].to_owned(), number(&found[2]), number(&found[3]), found[4].to_owned()));
        } else if let Some(found) = p.parse.captures(line) {
            let file = Path::new(&found[1]);
            let name = file.file_name().unwrap_or_default();
            if let Some((_, line, column, message)) = fatal.iter().find(|(fatal, ..)| name == fatal.as_str())
                && let Some(file) = sources.source(file)
            {
                add(file, *line, Some(*column), message);
            }
        } else if let Some(found) = p.unplaced.captures(line) {
            let message = p.error.replace(&found[2], "");
            if !p.warning.is_match(&message) {
                add(found[1].into(), repeated(Path::new(&found[1]), &message), None, &message);
            }
        } else if let Some(found) = p.groovy.captures(line) {
            add(found[1].into(), number(&found[2]), Some(number(&found[4])), &found[3]);
        } else if let Some(found) = p.script.captures(line) {
            let reason = went_wrong(lines[i + 1..].iter().copied()).unwrap_or_default();
            scripts.push((PathBuf::from(&found[1]), number(&found[2]), summary(&reason)));
        } else if let Some(found) = p.task.captures(line) {
            task = Some((found[1].to_owned(), found[2].to_owned()));
        } else if let Some(found) = p.sax.captures(line) {
            // 没有写出文件时，只有处理 Manifest 的任务可以确定是哪一个。
            let manifest = || {
                let (module, _) = task.as_ref().filter(|(_, name)| name.contains("Manifest"))?;
                Some(sources.root.join(module.trim_matches(':').replace(':', "/")).join("src/main/AndroidManifest.xml"))
            };
            let file = found.get(1).map(|file| PathBuf::from(decode(file.as_str()))).or_else(manifest);
            if let Some(file) = file.filter(|file| file.is_file()) {
                add(file, number(&found[2]), Some(number(&found[3])), &found[4]);
            }
        }
    }
    for (file, line, message) in scripts {
        if !problems.iter().any(|problem| problem.file == file && problem.line == line) {
            problems.push(Problem { file, line, column: None, message });
        }
    }
    problems
}

/// 没有给出行号时，重复定义的资源在它最后一次出现的行，其他错误为第一行。
fn repeated(file: &Path, message: &str) -> usize {
    let line = PATTERNS.duplicate.captures(message).and_then(|found| {
        let name = format!("name=\"{}\"", &found[1]);
        let text = fs::read_to_string(file).ok()?;
        text.lines().enumerate().filter(|(_, line)| line.contains(&name)).last().map(|(i, _)| i + 1)
    });
    line.unwrap_or(1)
}

/// javac 在说明之后写出源码，用 `^` 指出列，再写出找不到的符号等。
fn java_details(lines: &[&str]) -> (Option<usize>, Option<String>) {
    const DISTANCE: usize = 8;
    let Some(caret) = lines.iter().take(DISTANCE).position(|line| line.trim_start() == "^") else { return (None, None) };
    let detail = lines.get(caret + 1).filter(|line| line.starts_with("  ")).and_then(|line| line.trim_start().split_once(": "));
    let detail = detail.filter(|(name, _)| !name.contains(['/', '\\', ' ']));
    (Some(lines[caret].chars().count()), detail.map(|(name, value)| format!("{name}: {}", value.trim_start())))
}

/// `file:` 地址中的路径。
fn decode(url: &str) -> String {
    let (mut bytes, mut rest) = (Vec::new(), url.as_bytes());
    while let [first, tail @ ..] = rest {
        let code = tail.get(..2).filter(|_| *first == b'%').and_then(|code| std::str::from_utf8(code).ok());
        if let Some(byte) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            bytes.push(byte);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    let path = String::from_utf8_lossy(&bytes).into_owned();
    // Windows 上为 /C:/a。
    let has_drive = matches!(path.as_bytes(), [b'/', drive, b':', ..] if drive.is_ascii_alphabetic());
    if has_drive { path[1..].to_owned() } else { path }
}

/// 由 Android Gradle 插件的记录查找资源的源文件。
pub struct Sources<'a> {
    root: &'a Path,
    /// 正在构建的变体。
    variant: &'a str,
    /// 各模块的目录与构建目录，后者可能不在模块中，如 Flutter 项目。
    modules: Vec<(PathBuf, PathBuf)>,
    /// 所有模块的记录。错误可能很多，只查找一次。
    records: OnceCell<Records>,
}

/// 一些模块的中间结果中的记录，用到时才查找，正在构建的变体在前。
struct Records {
    /// 模块存放中间结果的目录。
    folders: Vec<PathBuf>,
    /// 合并后的资源文件来自哪里，每个文件一份。
    blames: OnceCell<Vec<PathBuf>>,
    /// 目录在插件内部的名称，每行为名称、空格与目录。各变体有自己的记录，名称可能相同。
    names: OnceCell<Vec<String>>,
}

impl Records {
    fn new(folders: Vec<PathBuf>) -> Self {
        Self { folders, blames: OnceCell::new(), names: OnceCell::new() }
    }

    /// 名称包含 `kind` 的目录里的全部文件。
    fn files(&self, kind: &str) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let kinds = self.folders.iter().flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten());
        for folder in kinds.filter(|entry| entry.file_name().to_string_lossy().contains(kind)) {
            walk(&folder.path(), DEPTH, &|_| false, &mut |file, _| files.push(file.to_owned()));
        }
        files
    }
}

impl<'a> Sources<'a> {
    /// `folder` 是初始化脚本写入结果的目录，其中没有的模块按默认的位置查找。
    pub fn new(root: &'a Path, variant: &'a str, folder: &Path) -> Self {
        let files = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
        let files = files.filter(|file| file.to_string_lossy().ends_with(".folders.txt"));
        let modules = files.filter_map(|file| {
            let text = fs::read_to_string(file).ok()?;
            let (module, build) = text.split_once('\n')?;
            Some((module.into(), build.into()))
        });
        Self { root, variant, modules: modules.collect(), records: OnceCell::new() }
    }

    /// `file` 是中间结果时，返回模块的目录、存放中间结果的目录与其中的路径。
    fn split(&self, file: &Path) -> Option<(PathBuf, PathBuf, String)> {
        let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let known = self.modules.iter().find_map(|(module, build)| {
            let folder = build.join("intermediates");
            let rest = file.strip_prefix(&folder).ok()?;
            Some((module.clone(), text(rest), folder))
        });
        if let Some((module, rest, folder)) = known {
            return Some((module, folder, rest));
        }
        let text = text(file);
        let (module, rest) = text.split_once("/build/intermediates/")?;
        Some((module.into(), Path::new(module).join("build/intermediates"), rest.to_owned()))
    }

    /// `name` 是目录在插件内部的名称，`file` 是其中的路径。
    fn locate(&self, name: &str, file: &str, line: usize) -> Option<(PathBuf, usize)> {
        let records = self.records.get_or_init(|| Records::new(self.intermediates()));
        let source = self.before_merge(records, &format!("{name}:/{file}"), line);
        source.or_else(|| Some((self.named(records, name, file)?, line)))
    }

    /// `file` 是由多个文件合并而成的中间结果时，返回源文件中的位置。
    fn unmerge(&self, file: &Path, line: usize) -> Option<(PathBuf, usize)> {
        let (_, folder, rest) = self.split(file)?;
        let (_, merged) = rest.split_once("/merged.dir/")?;
        self.before_merge(&Records::new(vec![folder]), &format!(":/{merged}"), line)
    }

    /// `merged` 是合并后的文件在插件内部的名称，或其中的后一部分。
    fn before_merge(&self, records: &Records, merged: &str, line: usize) -> Option<(PathBuf, usize)> {
        let name = format!("{}.json", Path::new(merged).file_stem()?.to_string_lossy());
        let blames = records.blames.get_or_init(|| self.sort(records.files("merged_res_blame_folder")));
        let mut blames = blames.iter().filter(|blame| blame.file_name() == Some(name.as_ref()));
        let (source, line) = blames.find_map(|blame| original(&fs::read_to_string(blame).ok()?, merged, line))?;
        let source = match source.split_once(":/") {
            // Windows 的盘符只有一个字母。
            Some((name, file)) if name.len() > 1 => self.named(records, name, file)?,
            _ => source.into(),
        };
        Some((source, line))
    }

    /// 目录 `name` 中的文件。名称末尾的编号在增量构建后可能已经改变，因此编号相同的优先，其次只比较前面的部分。
    fn named(&self, records: &Records, name: &str, file: &str) -> Option<PathBuf> {
        let base = |name: &str| name.rsplit_once('-').map_or(name, |(base, _)| base).to_owned();
        let texts = records.names.get_or_init(|| {
            let maps = self.sort(records.files("source_set_path_map"));
            maps.iter().filter(|map| map.ends_with("file-map.txt")).filter_map(|map| fs::read_to_string(map).ok()).collect()
        });
        let folders = || texts.iter().flat_map(|text| text.lines()).filter_map(|line| line.split_once(' '));
        let same = folders().filter(|(found, _)| *found == name);
        let similar = folders().filter(|(found, _)| base(found) == base(name));
        same.chain(similar).map(|(_, folder)| Path::new(folder).join(file)).find(|file| file.is_file())
    }

    /// 中间结果中的资源文件来自模块的哪个源文件。
    fn source(&self, file: &Path) -> Option<PathBuf> {
        let Some((module, ..)) = self.split(file) else { return Some(file.to_owned()) };
        let name = file.file_name()?;
        let mut found = Vec::new();
        walk(&module.join("src"), DEPTH, &|_| false, &mut |source, _| {
            if source.file_name() == Some(name) && source.parent().and_then(Path::file_name) == file.parent().and_then(Path::file_name) {
                found.push(source.to_owned());
            }
        });
        // 无法确定是哪一个时不猜测。
        found.pop().filter(|_| found.is_empty())
    }

    /// 各模块存放中间结果的目录。
    fn intermediates(&self) -> Vec<PathBuf> {
        let mut folders: Vec<_> = self.modules.iter().map(|(_, build)| build.join("intermediates")).collect();
        walk_project(self.root, &mut |file, name| {
            if is_script(name) {
                folders.extend(file.parent().map(|folder| folder.join("build/intermediates")));
            }
        });
        folders.sort();
        folders.dedup();
        folders
    }

    /// 正在构建的变体在前。库模块的变体可能只有其中的构建类型。
    fn sort(&self, mut files: Vec<PathBuf>) -> Vec<PathBuf> {
        let variant = self.variant.to_lowercase();
        let rank = |file: &PathBuf| {
            let names = file.iter().map(|name| name.to_string_lossy().to_lowercase());
            std::cmp::Reverse(names.filter(|name| variant.ends_with(name.as_str())).map(|name| name.len()).max())
        };
        files.sort_by_cached_key(rank);
        files
    }
}

/// 合并后的文件中的一行来自哪里。记录中的行从 0 开始，同一文件的多段以逗号分隔。
fn original(blame: &str, merged: &str, line: usize) -> Option<(String, usize)> {
    let blame = json::parse(blame).ok()?;
    let line = line.checked_sub(1)?;
    let logs = blame.get("logs").items();
    let name = |log: &json::Value| log.get("outputFile").as_str().unwrap_or_default().to_owned();
    // 有的版本在名称前加上了 Gradle 守护进程的目录，同一文件的来源可能分在几处。
    let same = logs.iter().filter(|log| name(log) == merged);
    let similar = logs.iter().filter(|log| name(log).ends_with(merged));
    same.chain(similar).flat_map(|log| log.get("map").items()).find_map(|part| {
        // 增量构建时没有改动的部分在来源中的行为 -1，这里为 `None`。
        let numbers = |side: &str, key: &str| -> Option<Vec<Option<usize>>> {
            Some(part.get(side).get(key).as_str()?.split(',').map(|text| text.parse().ok()).collect())
        };
        let (from, starts) = (numbers("from", "startLines")?, numbers("to", "startLines")?);
        // 只有一行时没有结束的行。
        let ends = numbers("to", "endLines").unwrap_or_else(|| starts.clone());
        let line = from.iter().zip(starts.iter().zip(&ends)).find_map(|(from, (start, end))| {
            let (from, start, end) = ((*from)?, (*start)?, (*end)?);
            (start..=end).contains(&line).then(|| from + line - start + 1)
        })?;
        Some((part.get("source").as_str()?.to_owned(), line))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(output: &str) -> Vec<String> {
        let sources = Sources::new(Path::new("/none"), "debug", Path::new(""));
        find(output, &sources).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn matches_plugin_pattern() {
        let plugin = json::parse(include_str!("../../../plugins/android/plugin.json")).unwrap();
        let pattern = plugin.get("problemPatterns").get("gradle");
        let regex = Regex::new(pattern.get("regexp").as_str().unwrap()).unwrap();
        let groups = |column| {
            let problem = Problem { file: PathBuf::from("C:\\a b\\B.kt"), line: 3, column, message: String::from("x: 1:2: y") };
            let text = problem.to_string();
            let found = regex.captures(&text).unwrap();
            (1..=5).map(|i| found.get(i).map_or("", |group| group.as_str()).to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(groups(Some(16)), ["error", "C:\\a b\\B.kt", "3", "16", "x: 1:2: y"]);
        assert_eq!(groups(None), ["error", "C:\\a b\\B.kt", "3", "", "x: 1:2: y"]);
    }

    #[test]
    fn finds_kotlin_errors() {
        let output = "w: file:///p/A.kt:1:2 old\n\
            e: file:///p/%E5%B8%A6%20%E7%A9%BA/Bad.kt:3:16 Initializer type mismatch: expected 'Int'.\n\
            e: file:///C:/p/build.gradle.kts:2:11: Unresolved reference 'nope'.\n\
            e: /p/Old.kt: (4, 5): Unresolved reference: x\n\
            e: [ksp] /p/K.kt:7: No provider\n\
            e: /p/build/stubs/S.java:9: error: cannot find symbol\n\
            e: org.jetbrains.kotlin.util.FileAnalysisException: While analysing /p/A.kt:3:5: java.lang.IllegalStateException: x\n\
            e: org.jetbrains.kotlin.Other: failed on Some.thing: 5: x\n\
            e: warnings found and -Werror specified\n";
        assert_eq!(
            problems(output),
            [
                "error: /p/带 空/Bad.kt:3:16: Initializer type mismatch: expected 'Int'.",
                "error: C:/p/build.gradle.kts:2:11: Unresolved reference 'nope'.",
                "error: /p/Old.kt:4:5: Unresolved reference: x",
                "error: /p/K.kt:7: No provider",
                "error: /p/build/stubs/S.java:9: cannot find symbol",
                "error: /p/A.kt:3:5: The Kotlin compiler crashed: java.lang.IllegalStateException: x",
            ]
        );
    }

    #[test]
    fn finds_java_errors_once() {
        let error = "/p/a b/J.java:4: error: cannot find symbol\n  void f() { bar(); }\n             ^\n  symbol:   method bar()\n  location: class J\n";
        let again: String = error.lines().map(|line| format!("  {line}\n")).collect();
        let output = format!(
            "/p/J.java:1: warning: [removal] x\n{error}{again}/p/J.java:3: 错误: 不兼容的类型: String无法转换为int\n  int x = \"s\";\n          ^\n/p/J.java:5: 警告: 过时\nC:\\p\\J.java:6: error: ';' expected\n"
        );
        assert_eq!(
            problems(&output),
            [
                "error: /p/a b/J.java:4:14: cannot find symbol (symbol: method bar())",
                "error: /p/J.java:3:11: 不兼容的类型: String无法转换为int",
                "error: C:\\p\\J.java:6: ';' expected",
            ]
        );
    }

    #[test]
    fn finds_resource_and_manifest_errors() {
        let output = "ERROR: /p/values/strings.xml: Resource and asset merger: Found item String/a more than one time\n\
            > /p/values/strings.xml: Error: Found item String/a more than one time\n\
            /p/values/colors.xml: Invalid <color> for given resource value.\n\
            /p/values/strings.xml:3:2: Invalid <color> for given resource value.\n\
            \x20    ERROR: /p/AndroidManifest.xml:2:3-61: AAPT: error: resource string/zz not found.\n\
            /p/AndroidManifest.xml:5:5-7:10 Error:\n\tElement activity#B duplicated\n\
            /p/AndroidManifest.xml:9:5-58 Warning:\n\tIgnored\n\
            /p/AndroidManifest.xml Error:\n\tValidation failed, exiting\n\
            > Resource compilation failed (Failed to compile resource file: /p/a b/l.xml: . Cause: javax.xml.stream.XMLStreamException: ParseError at [row,col]:[3,4]\n\
            \x20    Message: The element type \"a\" must be terminated.). Check logs for more details.\n\
            /p/M.kt:12: Error: Missing permission [MissingPermission]\n";
        assert_eq!(
            problems(output),
            [
                "error: /p/values/strings.xml:1: Found item String/a more than one time",
                "error: /p/values/colors.xml:1: Invalid <color> for given resource value.",
                "error: /p/values/strings.xml:3:2: Invalid <color> for given resource value.",
                "error: /p/AndroidManifest.xml:2:3: resource string/zz not found.",
                "error: /p/AndroidManifest.xml:5:5: Element activity#B duplicated",
                "error: /p/a b/l.xml:3:4: The element type \"a\" must be terminated.",
                "error: /p/M.kt:12: Missing permission [MissingPermission]",
            ]
        );
    }

    #[test]
    fn finds_script_errors() {
        let output = "e: file:///p/a.gradle.kts:2:11: Unresolved reference 'nope'.\n\n* Where:\nBuild file '/p/a.gradle.kts' line: 2\n\n* What went wrong:\nScript compilation error:\n\n\
            * Where:\nSettings file '/p/settings.gradle' line: 6\n\n* What went wrong:\nA problem occurred evaluating settings 'demo'.\n> Could not find method foo()\n\n* Try:\n> Run with --info\n\
            * Where:\nBuild file '/p/build.gradle' line: 3\n\n* What went wrong:\n> startup failed:\n  build file '/p/build.gradle': 3: Unexpected input: '{' @ line 3, column 5.\n";
        assert_eq!(
            problems(output),
            [
                "error: /p/a.gradle.kts:2:11: Unresolved reference 'nope'.",
                "error: /p/build.gradle:3:5: Unexpected input: '{'",
                "error: /p/settings.gradle:6: Could not find method foo()",
            ]
        );
    }

    #[test]
    fn locates_resources() {
        let root = std::env::temp_dir().join(format!("winc-problems-{}", std::process::id()));
        let write = |file: &str, text: &str| {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        let res = root.join("app/src/main/res");
        write("app/build.gradle", "");
        write("app/src/main/res/layout/l.xml", "");
        write("app/src/main/res/values/t.xml", "");
        write("app/src/main/AndroidManifest.xml", "");
        // 其他变体的记录中，同一名称指向别的目录。
        for (variant, folder) in [("debug", "app/src/main/res"), ("release", "app/src/release/res")] {
            let map = format!("app-main-5 {}\n", root.join(folder).display());
            write(&format!("app/build/intermediates/source_set_path_map/{variant}/file-map.txt"), &map);
        }
        let blame = r#"{"logs":[{"outputFile":"/daemon/app-merge-1:/values/values.xml","map":[
            {"source":"app-main-5:/values/s.xml","from":{"startLines":"1"},"to":{"startLines":"2"}}]},
            {"outputFile":"app-merge-1:/values/values.xml","map":[
            {"source":"app-main-5:/values/s.xml","from":{"startLines":"-1,2"},"to":{"startLines":"2,7"}},
            {"source":"app-main-5:/values/t.xml","from":{"startLines":"1,2"},"to":{"startLines":"3,4","endLines":"3,6"}}]}]}"#;
        write("app/build/intermediates/merged_res_blame_folder/debug/out/multi-v2/values.json", blame);
        let sources = Sources::new(&root, "freeDebug", Path::new(""));
        assert_eq!(sources.locate("app-main-5", "layout/l.xml", 4), Some((res.join("layout/l.xml"), 4)));
        assert_eq!(sources.locate("app-merge-1", "values/values.xml", 6), Some((res.join("values/t.xml"), 4)));
        // 编号已经改变，或文件不存在。
        let merged = root.join("app/build/intermediates/incremental/debug/merged.dir/values/values.xml");
        assert_eq!(sources.unmerge(&merged, 6), Some((res.join("values/t.xml"), 4)));
        assert_eq!(sources.locate("app-main-9", "layout/l.xml", 4), Some((res.join("layout/l.xml"), 4)));
        assert_eq!(sources.locate("app-other-5", "layout/l.xml", 4), None);
        assert_eq!(sources.locate("app-main-5", "layout/none.xml", 4), None);

        write("app/src/main/res/values/s.xml", "<resources>\n<string name=\"a\"/>\n<string name=\"a\"/>\n</resources>");
        let output = format!(
            "[Fatal Error] l.xml:3:5: Not closed\n> Failed to parse XML file '{0}/app/build/intermediates/packaged_res/debug/layout/l.xml'\n\
            ERROR: {0}/app/src/main/res/values/s.xml: Resource and asset merger: Found item String/a more than one time\n",
            root.display()
        );
        assert_eq!(
            list(&output, &Sources::new(&root, "debug", Path::new("")), &root),
            "error: app/src/main/res/layout/l.xml:3:5: Not closed\n\
            error: app/src/main/res/values/s.xml:3: Found item String/a more than one time\n"
        );
        // 增量构建后，没有改动的部分在记录中的行为 -1，不影响其余部分，它自己的来源在另一处。
        assert_eq!(sources.locate("app-merge-1", "values/values.xml", 8), Some((res.join("values/s.xml"), 3)));
        assert_eq!(sources.locate("app-merge-1", "values/values.xml", 3), Some((res.join("values/s.xml"), 2)));

        let output = "     app-main-5:/layout/l.xml:4: error: attribute android:nope not found.\n\
            Execution failed for task ':app:createDebugCompatibleScreenManifests' (registered by plugin 'x').\n\
            > org.xml.sax.SAXParseException; lineNumber: 3; columnNumber: 4; The element type is wrong\n";
        assert_eq!(
            list(output, &Sources::new(&root, "debug", Path::new("")), &root),
            "error: app/src/main/res/layout/l.xml:4: attribute android:nope not found.\n\
            error: app/src/main/AndroidManifest.xml:3:4: The element type is wrong\n"
        );

        // 构建目录不在模块中。
        fs::create_dir_all(root.join("out")).unwrap();
        fs::rename(root.join("app/build"), root.join("out/app")).unwrap();
        write("result/%3Aapp.folders.txt", &format!("{}\n{}", root.join("app").display(), root.join("out/app").display()));
        let sources = Sources::new(&root, "freeDebug", &root.join("result"));
        assert_eq!(sources.locate("app-merge-1", "values/values.xml", 6), Some((res.join("values/t.xml"), 4)));
        let merged = root.join("out/app/intermediates/incremental/debug/merged.dir/values/values.xml");
        assert_eq!(sources.unmerge(&merged, 6), Some((res.join("values/t.xml"), 4)));
        assert_eq!(sources.source(&root.join("out/app/intermediates/packaged_res/debug/layout/l.xml")), Some(res.join("layout/l.xml")));
        fs::remove_dir_all(&root).unwrap();
    }
}
