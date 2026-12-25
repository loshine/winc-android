//! 从 Gradle 读取项目中的应用模块与变体，并构建它们。
//!
//! 执行项目自己的 Gradle，附加一个初始化脚本，由 Android Gradle 插件报告结果，不改动项目。
//! 这可能需要几十秒，因此结果保存在数据目录中，构建脚本没有变化时直接使用。

mod output;
mod problems;

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use crate::adb::find_program;
use crate::context::Context;
use crate::java;
use crate::json::{self, Value};
use crate::process::spawn_detached;
use crate::sdk;
use crate::shell::Environment;
use crate::util::{data_folder, digest, file_name, spawn, walk, write_atomically};

const SCRIPT: &str = include_str!("gradle/model.init.gradle");
const TASK: &str = "wincAndroidModel";
/// 不带路径，在每个有这个任务的模块中执行。
const CLEAN: &str = "clean";
const DEPTH: usize = 8;
/// 存放构建逻辑的目录，其中的源码也会影响变体。
const BUILD_LOGIC: [&str; 2] = ["buildSrc", "build-logic"];

/// 应用模块的一个变体。
#[derive(Clone, PartialEq, Debug)]
pub struct Variant {
    /// Gradle 中的路径，如 `:app`，根项目为 `:`。
    pub module: String,
    pub name: String,
    pub application_id: String,
    /// 是否是模块默认的变体，每个模块有一个。
    pub default: bool,
}

impl Variant {
    /// 用来选择它的文字，如 `:app:freeDebug`。
    pub fn id(&self) -> String {
        format!("{}:{}", self.module.trim_end_matches(':'), self.name)
    }
}

/// 构建一个变体的结果。
pub struct Built {
    /// APK 所在的目录。
    pub folder: PathBuf,
    /// 代码所用的包名，可能与应用的包名不同。
    pub namespace: String,
}

pub struct Gradle {
    pub root: PathBuf,
    /// 用户填写的 SDK 位置。
    sdk: Option<String>,
    /// 保存结果的目录，以及其中属于这个项目的文件的名称。
    folder: PathBuf,
    pub key: String,
}

impl Gradle {
    /// `project` 可以是 Gradle 项目、其中的模块，或 Android 部分在 `android` 目录中的 Flutter 与 React Native 项目。
    pub fn find(project: &Path, sdk: Option<&str>) -> Option<Self> {
        let is_root = |folder: &Path| ["settings.gradle.kts", "settings.gradle"].iter().any(|name| folder.join(name).is_file());
        let inner = project.join("android");
        let root =
            if is_root(project) || !is_root(&inner) { project.ancestors().find(|folder| is_root(folder))?.to_owned() } else { inner };
        let key = digest(&root.to_string_lossy());
        Some(Self { root, sdk: sdk.map(str::to_owned), folder: data_folder().join("gradle"), key })
    }

    fn file(&self, extension: &str) -> PathBuf {
        self.folder.join(format!("{}.{extension}", self.key))
    }

    fn saved(&self) -> Option<Value> {
        json::parse(&fs::read_to_string(self.file("json")).ok()?).ok()
    }

    /// 上次读取的结果，不论构建脚本是否有变化，没有读取过时为空。重新读取较慢，由用户决定何时同步。
    pub fn last(&self) -> Vec<Variant> {
        self.saved().map(|saved| parse(saved.get("modules"))).unwrap_or_default()
    }

    /// 上次读取的结果，构建脚本有变化时为 `None`。
    pub fn cached(&self) -> Option<Vec<Variant>> {
        let saved = self.saved()?;
        (saved.get("fingerprint").as_str() == Some(&self.fingerprint())).then(|| parse(saved.get("modules")))
    }

    /// 读取变体，构建脚本没有变化时使用上次的结果。
    ///
    /// 由不受影响的进程执行 Gradle，本进程提前结束时它仍会完成，下次就能用上。
    pub fn load(&self) -> Result<Vec<Variant>, String> {
        if let Some(variants) = self.cached() {
            return Ok(variants);
        }
        let failed = |e: std::io::Error| format!("Failed to sync the project - {e}");
        let mut command = Command::new(std::env::current_exe().map_err(failed)?);
        command.args(["sync", "--quiet", "true", "--reuse", "true", "--project"]).arg(&self.root);
        command.arg("--sdk").args(&self.sdk);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let output = spawn_detached(&mut command).and_then(|child| child.wait_with_output()).map_err(failed)?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        self.cached().ok_or_else(|| String::from("The build scripts changed while they were being read. Try again."))
    }

    /// 执行 Gradle 读取。`quiet` 为 `false` 时在终端中显示它的输出；`reuse` 表示其他进程刚读取过时使用其结果。
    pub fn sync(&self, quiet: bool, reuse: bool) -> Result<Vec<Variant>, String> {
        let failed = |e: std::io::Error| format!("Failed to sync the project - {e}");
        fs::create_dir_all(&self.folder).map_err(failed)?;
        // 同一项目同时只读取一次，进程结束时锁自动释放。
        let lock = File::create(self.file("lock")).map_err(failed)?;
        lock.lock().map_err(failed)?;
        if reuse && let Some(variants) = self.cached() {
            return Ok(variants);
        }
        // 读取期间的改动留到下次。
        let fingerprint = self.fingerprint();
        let output = self.folder.join(&self.key);
        // 上次可能没有正常结束。
        let _ = fs::remove_dir_all(&output);
        fs::create_dir_all(&output).map_err(failed)?;
        let result = self.model_command(&output).and_then(|mut command| {
            command.arg(TASK);
            if quiet { self.log(command) } else { self.show(command, "", &output) }
        });
        let result = result.and_then(|()| read_modules(&output).map_err(failed));
        if let Err(e) = fs::remove_dir_all(&output) {
            crate::log::warn(format_args!("Failed to delete {}", output.display()), e);
        }
        let modules = result?;
        let saved = Value::object([("fingerprint", fingerprint.as_str().into()), ("modules", modules.clone())]);
        write_atomically(&self.file("json"), &saved.to_string()).map_err(failed)?;
        Ok(parse(&modules))
    }

    /// 构建变体并在终端中显示 Gradle 的输出，返回 APK 所在的目录。`clean` 表示先删除所有模块的构建结果。
    pub fn build(&self, id: &str, clean: bool) -> Result<Built, String> {
        let failed = |e: std::io::Error| format!("Failed to build the app - {e}");
        let (module, name) = id.rsplit_once(':').ok_or_else(|| format!("Unknown variant: {id}"))?;
        // 目录固定，同时构建时各变体写各自的文件。
        let output = self.folder.join(format!("{}.apk", self.key));
        fs::create_dir_all(&output).map_err(failed)?;
        let result = self.model_command(&output).and_then(|mut command| {
            // 在同一次执行中，Gradle 按给出的顺序先清理再构建，并行执行时也一样。
            if clean {
                command.arg(CLEAN);
            }
            command.arg(format!("{module}:wincAndroidApk-{name}"));
            self.show(command, name, &output)
        });
        result.map_err(|e| {
            // 选择时用的是上次的结果，变体可能已经不存在。
            if self.cached().is_some() { e } else { format!("{e} {OUTDATED}") }
        })?;
        let text = fs::read_to_string(output.join(format!("{}-{name}.apk.txt", module_file(module)))).map_err(failed)?;
        let (namespace, folder) = text.split_once('\n').unwrap_or_default();
        Ok(Built { folder: PathBuf::from(folder), namespace: namespace.to_owned() })
    }

    /// 删除所有模块的构建结果，在终端中显示 Gradle 的输出。不用初始化脚本，因此不限 Android Gradle 插件的版本。
    pub fn clean(&self) -> Result<(), String> {
        let mut command = self.command()?;
        command.arg(CLEAN);
        // 没有初始化脚本写入的结果。
        self.show(command, "", Path::new(""))
    }

    /// 附加了初始化脚本的 Gradle，还需要加上任务。结果由脚本写入 `output`。
    fn model_command(&self, output: &Path) -> Result<Command, String> {
        // 路径与内容都不变，Gradle 才能重复使用配置缓存。
        let script = self.folder.join("model.init.gradle");
        if fs::read_to_string(&script).ok().as_deref() != Some(SCRIPT) {
            write_atomically(&script, SCRIPT).map_err(not_run)?;
        }
        let mut property = std::ffi::OsString::from("-Dwinc.android.model=");
        property.push(output);
        let mut command = self.command()?;
        command.arg("--init-script").arg(&script).arg(property);
        Ok(command)
    }

    /// 把 Gradle 的输出写入日志，失败原因从中提取。
    fn log(&self, mut command: Command) -> Result<(), String> {
        output::prepare(&mut command);
        let log = self.file("log");
        // 不能用管道：Gradle 的守护进程可能一直占用它。
        let file = File::create(&log).map_err(not_run)?;
        command.arg("--console=plain").stdin(Stdio::null()).stdout(file.try_clone().map_err(not_run)?).stderr(file);
        if command.status().map_err(not_run)?.success() {
            return Ok(());
        }
        let text = fs::read(&log).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        Err(format!("Gradle could not read the project.\n{}", failure(&text)))
    }

    /// 在终端中显示 Gradle 的输出，失败时把其中的错误整理成 Winc 能识别的格式，用来跳转到源码。`variant` 是正在构建的变体，
    /// `output` 是初始化脚本写入结果的目录。
    fn show(&self, command: Command, variant: &str, output: &Path) -> Result<(), String> {
        let (status, text) = output::run(command).map_err(not_run)?;
        if status.success() {
            return Ok(());
        }
        // Winc 在同一目录中查找相对路径。
        let folder = std::env::current_dir().unwrap_or_else(|_| self.root.clone());
        Err(format!("\n{}{FAILED}", problems::list(&text, &problems::Sources::new(&self.root, variant, output), &folder)))
    }

    /// 项目自带的 Gradle，没有时用 `PATH` 中的。
    fn command(&self) -> Result<Command, String> {
        let environment = Environment::of_folder(&self.root);
        let wrapper = self.root.join(if cfg!(windows) { "gradlew.bat" } else { "gradlew" });
        let mut command = if !wrapper.is_file() {
            let folders = environment.path_folders();
            let batch = || folders.iter().map(|folder| folder.join("gradle.bat")).find(|file| cfg!(windows) && file.is_file());
            let program = find_program("gradle", folders.clone()).or_else(batch);
            Command::new(program.ok_or_else(|| format!("{} was not found in {}", file_name(&wrapper), self.root.display()))?)
        } else if cfg!(windows) {
            Command::new(wrapper)
        } else {
            // 从版本库取出的文件可能没有执行权限，因此不直接执行。
            let mut command = Command::new(shell_of(&fs::read(&wrapper).unwrap_or_default()));
            command.arg(wrapper);
            command
        };
        command.current_dir(&self.root).envs(environment.variables());
        if let Some(java) = java::home_for_gradle(&environment) {
            command.env("JAVA_HOME", java);
        }
        // 项目的 local.properties 优先于环境变量。
        if (self.sdk.is_some() || (environment.get("ANDROID_HOME").is_none() && environment.get("ANDROID_SDK_ROOT").is_none()))
            && let Some(sdk) = sdk::folders(self.sdk.as_deref(), &self.root).into_iter().find(|folder| folder.is_dir())
        {
            // 两个变量不一致时 Android Gradle 插件会报错。
            command.env("ANDROID_HOME", sdk).env_remove("ANDROID_SDK_ROOT");
        }
        Ok(command)
    }

    /// 构建脚本的内容的摘要。切换分支后再切回来，仍可使用原来的结果。
    fn fingerprint(&self) -> String {
        let mut files = Vec::new();
        walk_project(&self.root, &mut |file, name| {
            let is_setting = name.ends_with(".versions.toml") || matches!(name, "gradle.properties" | "gradle-wrapper.properties");
            if is_script(name) || is_setting {
                files.push(file.to_owned());
            }
        });
        for folder in BUILD_LOGIC {
            let skipped = |name: &str| name.starts_with('.') || name == "build";
            walk(&self.root.join(folder), usize::MAX, &skipped, &mut |file, _| files.push(file.to_owned()));
        }
        files.sort();
        files.dedup();
        let mut hasher = DefaultHasher::new();
        for file in files {
            file.strip_prefix(&self.root).unwrap_or(&file).hash(&mut hasher);
            // 读取期间可能被删除，与不存在相同。
            fs::read(&file).unwrap_or_default().hash(&mut hasher);
        }
        format!("{:016x}", hasher.finish())
    }

    /// 显示给用户的模块名称。
    pub fn title(&self, module: &str) -> String {
        if module == ":" { file_name(&self.root) } else { module.trim_start_matches(':').to_owned() }
    }
}

/// 子命令 `sync`：重新读取并列出结果。选项 `--quiet` 与 `--reuse` 只由 [`Gradle::load`] 使用。
pub fn sync(context: &Context) -> Result<String, String> {
    let gradle = find(context)?;
    let quiet = context.option("--quiet") == "true";
    let variants = gradle.sync(quiet, context.option("--reuse") == "true")?;
    let mut out = String::new();
    for (i, variant) in variants.iter().enumerate() {
        if i == 0 || variants[i - 1].module != variant.module {
            out += &format!("\n{}\n", gradle.title(&variant.module));
        }
        let mark = if variant.default { " (default)" } else { "" };
        out += &format!("  {}{mark} - {}\n", variant.name, variant.application_id);
    }
    Ok(if out.is_empty() { format!("\n{NO_MODULES}\n") } else { out })
}

/// 子命令 `variants`：每行一个变体，依次为 [`Variant::id`]、制表符与名称，模块默认的变体在前。
///
/// 供 Winc 的对话框使用。查找失败时它只显示“未找到”，因此原因也作为一行列出，值为 [`AUTO`]。
/// 有上次的结果时直接使用，没有时才读取。读取较慢时由 [`Gradle::load`] 启动的进程继续。
pub fn variants(context: &Context) -> Result<String, String> {
    let gradle = match find(context) {
        Ok(gradle) => Arc::new(gradle),
        Err(message) => return Ok(note(&message)),
    };
    let last = gradle.last();
    if !last.is_empty() {
        let note = if gradle.cached().is_some() { String::new() } else { note(OUTDATED) };
        return Ok(note + &list(&gradle, &last));
    }
    let (sender, receiver) = mpsc::channel();
    let loading = gradle.clone();
    spawn("variants", move || drop(sender.send(loading.load())));
    Ok(match receiver.recv_timeout(MAX_WAIT) {
        Ok(Ok(variants)) if variants.is_empty() => note(NO_MODULES),
        Ok(Ok(variants)) => list(&gradle, &variants),
        Ok(Err(message)) => note(&format!("Gradle failed, sync the project to see why: {}", summary(&message))),
        Err(_) => note("Still reading the project, open this list again in a while"),
    })
}

fn list(gradle: &Gradle, variants: &[Variant]) -> String {
    let line = |variant: &Variant| {
        format!("{}\t{} · {} · {}\n", variant.id(), gradle.title(&variant.module), variant.name, variant.application_id)
    };
    variants.iter().map(line).collect()
}

/// 对话框打开列表后最多等待的时间。
const MAX_WAIT: Duration = Duration::from_secs(8);

/// 列表中说明行的值，选中时与没有选择相同。
const AUTO: &str = ":";

/// 选项 `--variant`，即对话框中选择的变体，见 [`Variant::id`]。没有选择或选中说明行时为空。
pub fn chosen_variant(context: &Context) -> &str {
    Some(context.option("--variant")).filter(|id| *id != AUTO).unwrap_or_default()
}

fn note(text: &str) -> String {
    format!("{AUTO}\t⚠ {text}\n")
}

/// 失败原因中最具体的一行，即嵌套最深的一条。
pub fn summary(message: &str) -> String {
    const MAX: usize = 120;
    let lines = || message.lines().map(str::trim).filter(|line| !line.is_empty());
    let line = lines().rfind(|line| line.starts_with("> ")).or_else(|| lines().next_back()).unwrap_or_default();
    let line = line.trim_start_matches("> ");
    if line.chars().count() > MAX { line.chars().take(MAX).chain(['…']).collect() } else { line.to_owned() }
}

const OUTDATED: &str = "The build scripts changed since the last sync. Sync the project to update the variants.";
const FAILED: &str = "Gradle failed. See the messages above.";
pub const NO_MODULES: &str = "The project has no Android app modules.";

pub fn find(context: &Context) -> Result<Gradle, String> {
    Gradle::find(&context.root, context.sdk()).ok_or_else(|| format!("No Gradle project was found in {}", context.root.display()))
}

/// 运行 `gradlew` 所需的 shell。Flutter 与旧版本 Gradle 生成的使用 bash 的语法，在 sh 不是 bash 的系统上不能用 sh 运行。
fn shell_of(script: &[u8]) -> &'static str {
    let first = script.split(|byte| *byte == b'\n').next().unwrap_or_default();
    if first.starts_with(b"#!") && String::from_utf8_lossy(first).contains("bash") { "bash" } else { "sh" }
}

fn not_run(e: std::io::Error) -> String {
    format!("Failed to run Gradle - {e}")
}

/// 遍历项目与各模块的目录，不含源码与构建结果。
fn walk_project(root: &Path, visit: &mut dyn FnMut(&Path, &str)) {
    let skipped = |name: &str| name.starts_with('.') || matches!(name, "build" | "src" | "node_modules");
    walk(root, DEPTH, &skipped, visit);
}

fn is_script(name: &str) -> bool {
    name.ends_with(".gradle") || name.ends_with(".gradle.kts")
}

/// 初始化脚本为模块写入的文件的名称，与其中的写法一致。根项目的路径为空。
fn module_file(module: &str) -> String {
    let path = if module.is_empty() { ":" } else { module };
    path.replace('%', "%25").replace(':', "%3A")
}

/// 初始化脚本为每个应用模块写一个文件。
fn read_modules(folder: &Path) -> std::io::Result<Value> {
    let mut modules = Vec::new();
    for entry in fs::read_dir(folder)? {
        let file = entry?.path();
        if file.extension().is_some_and(|extension| extension == "json") {
            modules.push(json::parse(&fs::read_to_string(file)?).map_err(std::io::Error::other)?);
        }
    }
    Ok(Value::Array(modules))
}

/// 模块按路径排列，其中默认的变体在前，其余按名称排列。
fn parse(modules: &Value) -> Vec<Variant> {
    let mut variants = Vec::new();
    for module in modules.items() {
        let path = module.get("module").as_str().unwrap_or_default();
        let all = module.get("variants").items();
        let text = |variant: &Value, key: &str| variant.get(key).as_str().unwrap_or_default().to_owned();
        // 与 Android Studio 相同：优先使用构建脚本中指定的，其次是 debug 与名称最靠前的。
        let mut types: Vec<_> = module.get("defaultBuildTypes").strings().collect();
        if types.is_empty() {
            types.push(String::from("debug"));
        }
        let flavors: Vec<_> = module.get("defaultFlavors").strings().collect();
        let order = |variant: &&Value| {
            let others = variant.get("flavors").strings().filter(|flavor| !flavors.contains(flavor)).count();
            (!types.contains(&text(variant, "buildType")), others, text(variant, "name"))
        };
        let default = all.iter().min_by_key(order).map(|variant| text(variant, "name"));
        variants.extend(all.iter().map(|variant| {
            let name = text(variant, "name");
            let default = default.as_ref() == Some(&name);
            Variant { module: path.to_owned(), name, application_id: text(variant, "applicationId"), default }
        }));
    }
    variants.sort_by(|a, b| (&a.module, !a.default, &a.name).cmp(&(&b.module, !b.default, &b.name)));
    variants
}

/// Gradle 输出中说明失败原因的部分，没有时为最后几行。
fn failure(output: &str) -> String {
    let lines: Vec<_> = output.lines().map(str::trim_end).filter(|line| !line.is_empty()).collect();
    went_wrong(lines.iter().copied()).unwrap_or_else(|| lines[lines.len().saturating_sub(3)..].join("\n"))
}

/// Gradle 对失败原因的说明，没有时为 `None`。
fn went_wrong<'a>(mut lines: impl Iterator<Item = &'a str>) -> Option<String> {
    lines.find(|line| *line == "* What went wrong:")?;
    Some(lines.take_while(|line| !line.starts_with("* ")).collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_shell() {
        assert_eq!(
            ["#!/usr/bin/env bash\nJ=()", "#!/bin/sh\n# bash", "", "echo bash"].map(|text| shell_of(text.as_bytes())),
            ["bash", "sh", "sh", "sh"]
        );
    }

    fn module(path: &str, types: &str, flavors: &str, variants: &[(&str, &str, &str)]) -> String {
        let variants: Vec<_> = variants
            .iter()
            .map(|(name, kind, flavors)| {
                format!(r#"{{"name":"{name}","buildType":"{kind}","flavors":[{flavors}],"applicationId":"com.{name}"}}"#)
            })
            .collect();
        let variants = variants.join(",");
        format!(r#"{{"module":"{path}","defaultBuildTypes":[{types}],"defaultFlavors":[{flavors}],"variants":[{variants}]}}"#)
    }

    #[test]
    fn keeps_modules_apart() {
        assert_eq!(module_file(":a:b"), "%3Aa%3Ab");
        assert_ne!(module_file(":a:b"), module_file(":a.b"));
        assert_ne!(module_file(""), module_file(":root"));
        assert_ne!(module_file(":a%3Ab"), module_file(":a:b"));
    }

    #[test]
    fn chooses_default_variants() {
        let names = |module: String| {
            let variants = parse(&json::parse(&format!("[{module}]")).unwrap());
            assert_eq!(variants.iter().filter(|variant| variant.default).count(), 1);
            variants.into_iter().map(|variant| variant.name).collect::<Vec<_>>()
        };
        let flavored = [
            ("paidDebug", "debug", r#""paid""#),
            ("freeRelease", "release", r#""free""#),
            ("demoDebug", "debug", r#""demo""#),
            ("freeDebug", "debug", r#""free""#),
        ];
        assert_eq!(names(module(":a", "", "", &flavored)), ["demoDebug", "freeDebug", "freeRelease", "paidDebug"]);
        assert_eq!(names(module(":a", "", r#""free""#, &flavored))[0], "freeDebug");
        assert_eq!(names(module(":a", r#""release""#, "", &flavored))[0], "freeRelease");
        assert_eq!(names(module(":a", "", "", &[("release", "release", ""), ("beta", "beta", "")])), ["beta", "release"]);
    }

    #[test]
    fn names_variants() {
        let modules = [module(":b:c", "", "", &[("debug", "debug", "")]), module(":", "", "", &[("debug", "debug", "")])].join(",");
        let ids: Vec<_> = parse(&json::parse(&format!("[{modules}]")).unwrap()).iter().map(Variant::id).collect();
        assert_eq!(ids, [":debug", ":b:c:debug"]);
    }

    #[test]
    fn explains_failures() {
        let output = "FAILURE: Build failed with an exception.\n\n* Where:\nBuild file 'x'\n\n* What went wrong:\nPlugin was not found.\n\n- Core\n\n* Try:\n> Run\n";
        assert_eq!(failure(output), "Plugin was not found.\n- Core");
        assert_eq!(failure("a\n\nERROR: JAVA_HOME is not set\n"), "a\nERROR: JAVA_HOME is not set");
        assert_eq!(failure(""), "");
    }

    #[test]
    fn summarizes_failures() {
        let message = "Gradle could not read the project.\nA problem occurred configuring project ':a'.\n> Could not resolve all\n   > Cannot find a Java installation\n  detail";
        assert_eq!(summary(message), "Cannot find a Java installation");
        assert_eq!(summary("a\nERROR: JAVA_HOME is not set\n"), "ERROR: JAVA_HOME is not set");
        assert_eq!(summary(&"长".repeat(200)).chars().count(), 121);
    }

    #[test]
    fn finds_root_and_changes() {
        let folder = std::env::temp_dir().join(format!("winc-gradle-{}", std::process::id()));
        let android = folder.join("flutter/android");
        fs::create_dir_all(android.join("app/src/main")).unwrap();
        fs::create_dir_all(android.join("buildSrc/src")).unwrap();
        fs::write(android.join("settings.gradle"), "").unwrap();
        let root = |project: &Path| Gradle::find(project, None).map(|gradle| gradle.root);
        assert_eq!(root(&folder.join("flutter")), Some(android.clone()));
        assert_eq!(root(&android.join("app")), Some(android.clone()));
        assert_eq!(root(&folder), None);

        let gradle = Gradle::find(&android, None).unwrap();
        let first = gradle.fingerprint();
        fs::write(android.join("app/src/main/Main.kt"), "").unwrap();
        assert_eq!(gradle.fingerprint(), first);
        for file in ["app/build.gradle.kts", "buildSrc/src/Plugin.kt"] {
            let before = gradle.fingerprint();
            fs::write(android.join(file), "x").unwrap();
            assert_ne!(gradle.fingerprint(), before, "{file}");
            fs::remove_file(android.join(file)).unwrap();
            assert_eq!(gradle.fingerprint(), before, "{file}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn keeps_results_until_synced() {
        let folder = std::env::temp_dir().join(format!("winc-gradle-last-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let gradle = Gradle { root: folder.clone(), sdk: None, folder: folder.join(".saved"), key: String::from("k") };
        assert!(gradle.last().is_empty());
        let modules = json::parse(&format!("[{}]", module(":a", "", "", &[("debug", "debug", "")]))).unwrap();
        let saved = Value::object([("fingerprint", gradle.fingerprint().as_str().into()), ("modules", modules)]);
        write_atomically(&gradle.file("json"), &saved.to_string()).unwrap();
        assert_eq!((gradle.last().len(), gradle.cached().is_some()), (1, true));
        fs::write(folder.join("build.gradle"), "x").unwrap();
        assert_eq!((gradle.last().len(), gradle.cached().is_some()), (1, false));
        assert_eq!(list(&gradle, &gradle.last()), ":a:debug\ta · debug · com.debug\n");
        fs::remove_dir_all(&folder).unwrap();
    }
}
