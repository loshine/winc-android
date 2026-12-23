//! 保存在用户配置目录中的状态：过滤历史、收藏、格式与 Logcat 设置由所有项目共用，设备、过滤条件与视图按项目保存。

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::format::Format;
use crate::json::{self, Value};
use crate::util::{env, hash, home};

const DEFAULT_BUFFER: usize = 1024 * 1024;
pub const MAX_BUFFER: usize = 100 * 1024 * 1024;
const MAX_HISTORY: usize = 20;

pub struct State {
    shared_file: PathBuf,
    project_file: PathBuf,

    pub favorites: Vec<String>,
    named: Vec<String>,
    history: Vec<String>,
    pub last_filter: String,
    pub standard: Format,
    pub compact: Format,
    pub compact_by_default: bool,
    pub buffer_size: usize,
    /// 项目首次打开时沿用最近使用的过滤条件，否则为 `package:mine`。
    pub last_filter_is_default: bool,
    pub history_in_completion: bool,
    pub ignored_tags: BTreeSet<String>,
    pub ignored_apps: BTreeSet<String>,
    pub foldings: Vec<String>,

    pub device: Option<String>,
    pub filter: Option<String>,
    pub match_case: bool,
    pub soft_wrap: bool,
    pub compact_view: bool,
    pub export_folder: Option<String>,
}

impl State {
    pub fn new(folder: &Path, project_root: &Path) -> Self {
        let project_file = folder.join("projects").join(format!("{:x}.json", hash(&project_root.to_string_lossy())));
        let project = read(&project_file);
        let text = |key: &str| project.get(key).as_str().map(str::to_owned);
        let flag = |key: &str| project.get(key).as_bool();
        let mut state = Self {
            shared_file: folder.join("logcat.json"),
            favorites: Vec::new(),
            named: Vec::new(),
            history: Vec::new(),
            last_filter: String::from("package:mine "),
            standard: Format::standard(),
            compact: Format::compact(),
            compact_by_default: false,
            buffer_size: DEFAULT_BUFFER,
            last_filter_is_default: false,
            history_in_completion: false,
            ignored_tags: BTreeSet::new(),
            ignored_apps: BTreeSet::new(),
            foldings: Vec::new(),
            device: text("device"),
            filter: text("filter"),
            match_case: flag("matchCase").unwrap_or(false),
            soft_wrap: flag("softWrap").unwrap_or(false),
            compact_view: false,
            export_folder: text("exportFolder"),
            project_file,
        };
        state.load_shared();
        state.compact_view = flag("compactView").unwrap_or(state.compact_by_default);
        state
    }

    /// 重新读取共用部分：其他标签页可能已经修改过。
    pub fn load_shared(&mut self) {
        let map = read(&self.shared_file);
        let flag = |key: &str| map.get(key).as_bool().unwrap_or(false);
        self.favorites = map.get("favorites").strings().collect();
        self.named = map.get("named").strings().collect();
        self.history = map.get("history").strings().collect();
        self.foldings = map.get("foldings").strings().collect();
        self.ignored_tags = map.get("ignoredTags").strings().collect();
        self.ignored_apps = map.get("ignoredApps").strings().collect();
        if let Some(filter) = map.get("lastFilter").as_str() {
            self.last_filter = filter.to_owned();
        }
        self.standard = Format::from_json(map.get("standard"), Format::standard());
        self.compact = Format::from_json(map.get("compact"), Format::compact());
        self.compact_by_default = flag("compactByDefault");
        self.buffer_size = map.get("bufferSize").as_i64().map_or(DEFAULT_BUFFER, |size| size.clamp(1024, MAX_BUFFER as i64) as usize);
        self.last_filter_is_default = flag("lastFilterIsDefault");
        self.history_in_completion = flag("historyInCompletion");
    }

    /// 修改共用部分并保存，保留其他标签页已有的修改。
    pub fn update_shared(&mut self, edit: impl FnOnce(&mut Self)) {
        self.load_shared();
        edit(self);
        let value = Value::object([
            ("favorites", self.favorites.iter().collect()),
            ("named", self.named.iter().collect()),
            ("history", self.history.iter().collect()),
            ("lastFilter", (&self.last_filter).into()),
            ("standard", self.standard.to_json()),
            ("compact", self.compact.to_json()),
            ("compactByDefault", self.compact_by_default.into()),
            ("bufferSize", self.buffer_size.into()),
            ("lastFilterIsDefault", self.last_filter_is_default.into()),
            ("historyInCompletion", self.history_in_completion.into()),
            ("ignoredTags", self.ignored_tags.iter().collect()),
            ("ignoredApps", self.ignored_apps.iter().collect()),
            ("foldings", self.foldings.iter().collect()),
        ]);
        save(&self.shared_file, &value);
    }

    pub fn save_project(&self) {
        let value = Value::object([
            ("device", self.device.as_ref().into()),
            ("filter", self.filter.as_ref().into()),
            ("matchCase", self.match_case.into()),
            ("softWrap", self.soft_wrap.into()),
            ("compactView", self.compact_view.into()),
            ("exportFolder", self.export_folder.as_ref().into()),
        ]);
        save(&self.project_file, &value);
    }

    pub fn add_history(&mut self, filter: &str, is_named: bool) {
        if filter.is_empty() {
            return;
        }
        self.update_shared(|state| {
            let favorite = state.favorites.iter().any(|other| other == filter);
            state.remove_history(filter);
            let list = if favorite {
                &mut state.favorites
            } else if is_named {
                &mut state.named
            } else {
                &mut state.history
            };
            list.insert(0, filter.to_owned());
            state.history.truncate(MAX_HISTORY);
            state.last_filter = filter.to_owned();
        });
    }

    pub fn set_favorite(&mut self, filter: &str, favorite: bool) {
        self.update_shared(|state| {
            state.remove_history(filter);
            let list = if favorite { &mut state.favorites } else { &mut state.history };
            list.insert(0, filter.to_owned());
        });
    }

    pub fn delete_history(&mut self, filter: &str) {
        self.update_shared(|state| state.remove_history(filter));
    }

    /// 依次为收藏的、已命名的与最近使用的过滤条件。
    pub fn saved_filters(&self) -> Vec<String> {
        [&self.favorites, &self.named, &self.history].into_iter().flatten().cloned().collect()
    }

    fn remove_history(&mut self, filter: &str) {
        for list in [&mut self.favorites, &mut self.named, &mut self.history] {
            list.retain(|other| other != filter);
        }
    }
}

fn read(file: &Path) -> Value {
    fs::read_to_string(file).ok().and_then(|text| json::parse(&text).ok()).unwrap_or(Value::Null)
}

/// 写入失败只影响下次启动，不打断查看日志。
fn save(file: &Path, value: &Value) {
    if let Err(e) = write(file, value) {
        crate::log::warn(format_args!("Failed to save {}", file.display()), e);
    }
}

/// 先写临时文件再替换，避免并行的标签页读到写了一半的内容。
fn write(file: &Path, value: &Value) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let temp = file.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::write(&temp, value.to_string()).and_then(|()| fs::rename(&temp, file));
    if result.is_err() {
        // 临时文件可能没有创建成功，删除失败时没有别的事可做。
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 各系统的用户配置目录。
pub fn default_folder() -> PathBuf {
    if let Some(folder) = env("WINC_ANDROID_HOME") {
        return PathBuf::from(folder);
    }
    let base = if cfg!(windows) {
        env("APPDATA").map_or_else(home, PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else {
        env("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from)
    };
    base.join("winc-android")
}
