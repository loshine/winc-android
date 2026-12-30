//! 当前项目：`package:mine` 对应的应用包名，以及堆栈中的源文件。

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use regex::Regex;

use crate::gradle::Gradle;
use crate::util::{file_name, regex, walk};

const MODULE_DEPTH: usize = 5;
const BUILT_DEPTH: usize = 6;

#[derive(Default)]
struct Detected {
    ids: Arc<BTreeSet<String>>,
    android: bool,
}

pub struct Project {
    pub root: PathBuf,
    gradle: Option<Gradle>,
    /// 用户在设置中填写了包名，不再自动识别。
    configured: bool,
    /// 不论识别的结果如何都包含的包名。
    included: Option<String>,
    detected: RwLock<Detected>,
    /// 源文件名到路径的索引。
    sources: RwLock<HashMap<String, Vec<PathBuf>>>,
}

/// 匹配构建脚本中 `key = "值"` 的几种写法。
macro_rules! quoted {
    ($key:literal) => {
        regex!(concat!($key, r#"(?:\.set\(|\s*=|\s*\(|\s)\s*["']([A-Za-z0-9._]+)["']"#))
    };
}

impl Project {
    /// `sdk` 是用户填写的 SDK 位置，`configured` 是用户填写的包名，以逗号分隔。
    pub fn new(root: PathBuf, sdk: Option<&str>, configured: &str) -> Self {
        let ids: BTreeSet<_> =
            configured.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|id| !id.is_empty()).map(str::to_owned).collect();
        let configured = !ids.is_empty();
        let gradle = Gradle::find(&root, sdk);
        Self {
            root,
            gradle,
            configured,
            included: None,
            detected: RwLock::new(Detected { ids: Arc::new(ids), android: configured }),
            sources: RwLock::default(),
        }
    }

    /// 识别的结果中总是包含 `application_id`。
    pub fn include(&mut self, application_id: String) {
        let detected = self.detected.get_mut().unwrap_or_else(|e| e.into_inner());
        Arc::make_mut(&mut detected.ids).insert(application_id.clone());
        detected.android = true;
        self.included = Some(application_id);
    }

    pub fn application_ids(&self) -> Arc<BTreeSet<String>> {
        self.detected.read().unwrap_or_else(|e| e.into_inner()).ids.clone()
    }

    /// 不再随项目变化的包名，自动识别时为 `None`。
    pub fn fixed_ids(&self) -> Option<Arc<BTreeSet<String>>> {
        self.configured.then(|| self.application_ids())
    }

    pub fn is_android(&self) -> bool {
        self.detected.read().unwrap_or_else(|e| e.into_inner()).android
    }

    /// 由 Gradle 读取包名，需要等待。随后应当 [`Self::refresh`]。
    pub fn sync(&self) -> Result<(), String> {
        self.gradle.as_ref().map_or(Ok(()), |gradle| gradle.load().map(drop))
    }

    /// 重新识别包名，返回是否有变化。优先使用 Gradle 报告的结果，构建脚本改动后还没有同步时只能推测。
    pub fn refresh(&self) -> bool {
        if self.configured {
            return false;
        }
        let variants = self.gradle.as_ref().and_then(Gradle::cached).unwrap_or_default();
        let (mut ids, mut android) = if variants.is_empty() {
            self.guess()
        } else {
            let ids: BTreeSet<_> = variants.into_iter().map(|variant| variant.application_id).collect();
            // Gradle 只报告应用本身的包名，仪器测试的从构建产物中得到。
            (ids.into_iter().chain(self.built_tests()).collect(), true)
        };
        if let Some(id) = &self.included {
            ids.insert(id.clone());
            android = true;
        }
        let mut detected = self.detected.write().unwrap_or_else(|e| e.into_inner());
        let changed = *detected.ids != ids || detected.android != android;
        *detected = Detected { ids: Arc::new(ids), android };
        changed
    }

    /// 已构建的仪器测试的包名，包括库模块的。
    fn built_tests(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::new();
        self.walk_modules(&mut |file| {
            if let Some(module) = file.parent() {
                for folder in ["build/outputs/apk/androidTest", "build/intermediates/apk/androidTest"] {
                    ids.append(&mut built_ids(&module.join(folder)));
                }
            }
        });
        ids
    }

    /// 遍历各模块的构建脚本。
    fn walk_modules(&self, visit: &mut dyn FnMut(&Path)) {
        let skipped = |name: &str| name.starts_with('.') || matches!(name, "build" | "src" | "node_modules" | "buildSrc");
        walk(&self.root, MODULE_DEPTH, &skipped, &mut |file, name| {
            if name == "build.gradle" || name == "build.gradle.kts" {
                visit(file);
            }
        });
    }

    /// 从构建脚本与构建产物推测包名，以及是否是 Android 项目。
    fn guess(&self) -> (BTreeSet<String>, bool) {
        let mut ids = BTreeSet::new();
        let mut android = false;
        self.walk_modules(&mut |file| android |= add_module(file, &mut ids));
        (ids, android)
    }

    /// 建立源文件名到路径的索引。
    pub fn index_sources(&self) {
        let mut index: HashMap<String, Vec<PathBuf>> = HashMap::new();
        let skipped = |name: &str| name.starts_with('.') || matches!(name, "build" | "node_modules");
        walk(&self.root, usize::MAX, &skipped, &mut |file, name| {
            if name.ends_with(".kt") || name.ends_with(".java") {
                index.entry(name.to_owned()).or_default().push(file.to_owned());
            }
        });
        *self.sources.write().unwrap_or_else(|e| e.into_inner()) = index;
    }

    pub fn has_source(&self, file_name: &str) -> bool {
        self.sources.read().unwrap_or_else(|e| e.into_inner()).contains_key(file_name)
    }

    /// 返回堆栈帧对应的源文件。有同名文件时只留目录与包名一致的，都不一致时全部返回。
    pub fn sources(&self, file_name: &str, method: &str) -> Vec<PathBuf> {
        let files = self.sources.read().unwrap_or_else(|e| e.into_inner()).get(file_name).cloned().unwrap_or_default();
        if files.len() < 2 {
            return files;
        }
        let parts: Vec<_> = method.split('.').collect();
        for length in (1..parts.len()).rev() {
            let folder: PathBuf = parts[..length].iter().collect();
            let same: Vec<_> = files.iter().filter(|file| file.parent().is_some_and(|parent| parent.ends_with(&folder))).cloned().collect();
            if !same.is_empty() {
                return same;
            }
        }
        files
    }
}

/// 目录中构建产物的包名。
fn built_ids(folder: &Path) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    walk(folder, BUILT_DEPTH, &|_| false, &mut |file, name| {
        if name == "output-metadata.json" {
            ids.extend(all(regex!(r#""applicationId"\s*:\s*"([^"]+)""#), &read(file)));
        }
    });
    ids
}

/// 收集一个模块的包名，返回它是否是 Android 模块。
fn add_module(build_file: &Path, ids: &mut BTreeSet<String>) -> bool {
    let source = read(build_file);
    let text = regex!(r"(?m)^\s*(//|\*|/\*).*$").replace_all(&source, "");
    let text = regex!(r"(?m)^.*apply[\s(]+false.*$").replace_all(&text, "");
    let mut built = BTreeSet::new();
    if let Some(module) = build_file.parent() {
        for folder in ["build/outputs/apk", "build/intermediates/apk"] {
            built.append(&mut built_ids(&module.join(folder)));
        }
    }
    let has_built = !built.is_empty();
    ids.append(&mut built);
    if !regex!(r"com\.android\.application|[aA]ndroid[._-]?[aA]pplication|\bapplicationId\b").is_match(&text) {
        return has_built || regex!(r"com\.android\.|[aA]ndroid[._-]?([aA]pplication|[lL]ibrary)|\bandroid\s*\{").is_match(&text);
    }
    let mut bases = all(quoted!(r"\bapplicationId"), &text);
    if bases.is_empty() && !has_built {
        bases = all(quoted!(r"\bnamespace"), &text);
    }
    // 渠道的后缀在前，构建类型的后缀在后。无法区分二者，因此列出所有组合，多出的包名不对应任何进程。
    let mut suffixes: Vec<String> = Vec::new();
    for suffix in all(quoted!(r"\bapplicationIdSuffix"), &text) {
        let suffix = if suffix.starts_with('.') { suffix } else { format!(".{suffix}") };
        if suffixes.len() < 16 && !suffixes.contains(&suffix) {
            suffixes.push(suffix);
        }
    }
    for base in bases {
        for first in &suffixes {
            ids.insert(format!("{base}{first}"));
            for second in suffixes.iter().filter(|second| *second != first) {
                ids.insert(format!("{base}{first}{second}"));
            }
        }
        ids.insert(base);
    }
    true
}

fn all(pattern: &Regex, text: &str) -> Vec<String> {
    pattern.captures_iter(text).map(|found| found[1].to_owned()).collect()
}

fn read(file: &Path) -> String {
    match fs::read(file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            crate::log::warn(format_args!("Failed to read {}", file_name(file)), e);
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_built_tests() {
        let root = std::env::temp_dir().join(format!("winc-project-{}", std::process::id()));
        for (file, id) in [("lib/build/outputs/apk/androidTest/debug", "com.lib.test"), ("lib/build/outputs/apk/debug", "com.lib")] {
            fs::create_dir_all(root.join(file)).unwrap();
            fs::write(root.join(file).join("output-metadata.json"), format!("{{\"applicationId\": \"{id}\"}}")).unwrap();
        }
        fs::write(root.join("lib/build.gradle"), "").unwrap();
        let project = Project::new(root.clone(), None, "");
        assert_eq!(project.built_tests(), BTreeSet::from([String::from("com.lib.test")]));
        fs::remove_dir_all(&root).unwrap();
    }
}
