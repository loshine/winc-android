//! 构建、安装并启动应用。在终端中运行，直接显示进度。

mod apk;
mod installer;
mod target;

use std::io::{IsTerminal, Write};

use crate::context::Context;
use crate::gradle::{self, Gradle, Variant};
use crate::json::{self, Value};
use crate::logcat::{self, Launched};
use crate::util::{data_folder, write_atomically};

use target::Target;

/// 提示用户选择设备或变体的说明，名称与工具栏按钮一致。
const SELECT: &str = "Use the “Select Device & Variant” button to choose one.";

/// 子命令 `run`。选项 `--select` 为 `true` 时，由 `--device`（见 [`crate::device::Device::id`]）
/// 与 `--variant`（见 [`Variant::id`]）指定并记住，否则使用上次的选择。空的一项自动决定。
/// 选项 `--logcat` 为 `true` 时，应用启动后在同一个终端中打开 Logcat。
pub fn run(context: &Context) -> Result<String, String> {
    let adb = context.adb()?;
    let gradle = gradle::find(context)?;
    let selection = if context.option("--select") == "true" {
        let selection = Selection { device: context.option("--device").to_owned(), variant: context.option("--variant").to_owned() };
        selection.save(&gradle);
        selection
    } else {
        Selection::load(&gradle)
    };

    // 先确定设备，避免构建之后才发现没有连接。模拟器在构建的同时启动。
    let target = Target::prepare(context, adb, &selection.device)?;
    let variant = choose_variant(&gradle, &selection.variant)?;
    say(&format!("Building {variant}"));
    let folder = gradle.build(&variant)?;
    let device = target.wait(adb)?;
    let app = apk::read(&folder, &device.abis)?;
    installer::install(adb, &device, &app)?;
    if !installer::launch(adb, &device, &app.application_id)? || context.option("--logcat") != "true" {
        return Ok(String::new());
    }
    if logcat::is_opened(context, &device.id) {
        say("Its log is shown in the Logcat that is already open.");
        return Ok(String::new());
    }
    // 不在终端中时不能显示。
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        logcat::open(context, Some(Launched { application_id: app.application_id, device: device.id }))?;
    }
    Ok(String::new())
}

/// 没有选择过时，使用第一个应用模块的默认变体，优先名为 `app` 的模块。
fn choose_variant(gradle: &Gradle, selected: &str) -> Result<String, String> {
    let variants = match gradle.cached() {
        Some(variants) => variants,
        // 是否存在由 Gradle 判断，不必先读取一遍。
        None if !selected.is_empty() => return Ok(selected.to_owned()),
        None => {
            say("Reading the app modules and variants");
            gradle.sync(false, true)?
        }
    };
    pick(&variants, selected)
}

fn pick(variants: &[Variant], selected: &str) -> Result<String, String> {
    if variants.is_empty() {
        return Err(gradle::NO_MODULES.to_owned());
    }
    if !selected.is_empty() {
        let found = variants.iter().map(Variant::id).find(|id| id == selected);
        return found.ok_or_else(|| format!("The variant {selected} no longer exists. {SELECT}"));
    }
    let mut defaults = variants.iter().filter(|variant| variant.default);
    let app = defaults.clone().find(|variant| variant.module == ":app").or_else(|| defaults.next());
    app.map(Variant::id).ok_or_else(|| gradle::NO_MODULES.to_owned())
}

/// 在这个项目中最近一次选择的设备与变体，没有时为空。
struct Selection {
    device: String,
    variant: String,
}

impl Selection {
    fn file(gradle: &Gradle) -> std::path::PathBuf {
        data_folder().join("run").join(format!("{}.json", gradle.key))
    }

    fn load(gradle: &Gradle) -> Self {
        let saved = std::fs::read_to_string(Self::file(gradle)).ok().and_then(|text| json::parse(&text).ok()).unwrap_or(Value::Null);
        let text = |key| saved.get(key).as_str().unwrap_or_default().to_owned();
        Self { device: text("device"), variant: text("variant") }
    }

    fn save(&self, gradle: &Gradle) {
        let value = Value::object([("device", (&self.device).into()), ("variant", (&self.variant).into())]);
        if let Err(e) = write_atomically(&Self::file(gradle), &value.to_string()) {
            crate::log::warn("Failed to save the selected device and variant", e);
        }
    }
}

/// 显示进行到哪一步。终端已关闭时写不出去，没有别的事可做。
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "\n{text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_variants() {
        let variant = |module: &str, name: &str, default| Variant {
            module: module.to_owned(),
            name: name.to_owned(),
            application_id: String::new(),
            default,
        };
        let mut variants = vec![variant(":a", "debug", true), variant(":app", "freeDebug", true), variant(":app", "paidDebug", false)];
        assert_eq!(pick(&variants, "").unwrap(), ":app:freeDebug");
        assert_eq!(pick(&variants, ":app:paidDebug").unwrap(), ":app:paidDebug");
        assert!(pick(&variants, ":app:gone").is_err() && pick(&[], "").is_err());
        variants.truncate(1);
        assert_eq!(pick(&variants, "").unwrap(), ":a:debug");
    }
}
