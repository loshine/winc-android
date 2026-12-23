//! 按项目记住的选择，以及最近一次运行的应用。

use std::path::PathBuf;

use crate::gradle::Gradle;
use crate::json::{self, Value};
use crate::logcat::Launched;
use crate::util::{data_folder, write_atomically};

#[derive(Default)]
pub struct Saved {
    /// 用户选择的设备，见 [`super::target::Target::prepare`]。
    pub device: String,
    /// 用户选择的变体，见 [`crate::gradle::Variant::id`]，为空时自动决定。
    pub variant: String,
    /// 最近一次安装的应用，每台设备一项。
    pub last: Vec<Launched>,
}

impl Saved {
    fn file(gradle: &Gradle) -> PathBuf {
        data_folder().join("run").join(format!("{}.json", gradle.key))
    }

    pub fn load(gradle: &Gradle) -> Self {
        std::fs::read_to_string(Self::file(gradle))
            .ok()
            .and_then(|text| json::parse(&text).ok())
            .map(|value| Self::of(&value))
            .unwrap_or_default()
    }

    fn of(value: &Value) -> Self {
        let text = |value: &Value, key| value.get(key).as_str().map(str::to_owned);
        let last = value.get("last").items().iter();
        Self {
            device: text(value, "device").unwrap_or_default(),
            variant: text(value, "variant").unwrap_or_default(),
            last: last
                .filter_map(|app| Some(Launched { application_id: text(app, "applicationId")?, device: text(app, "device")? }))
                .collect(),
        }
    }

    fn to_json(&self) -> Value {
        let app = |app: &Launched| Value::object([("applicationId", (&app.application_id).into()), ("device", (&app.device).into())]);
        let last = Value::Array(self.last.iter().map(app).collect());
        Value::object([("device", (&self.device).into()), ("variant", (&self.variant).into()), ("last", last)])
    }

    /// 修改并保存，保留同时运行的其他命令已有的修改。写入失败只影响下次运行。
    pub fn update(gradle: &Gradle, edit: impl FnOnce(&mut Self)) -> Self {
        let mut saved = Self::load(gradle);
        edit(&mut saved);
        if let Err(e) = write_atomically(&Self::file(gradle), &saved.to_json().to_string()) {
            crate::log::warn("Failed to save the selected device and variant", e);
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_saved_values() {
        let last = Launched { application_id: String::from("com.a"), device: String::from("AVD:P") };
        let saved = Saved { device: String::from("d"), variant: String::from(":app:debug"), last: vec![last] };
        let restored = Saved::of(&json::parse(&saved.to_json().to_string()).unwrap());
        let last = &restored.last[0];
        assert_eq!((&*restored.device, &*restored.variant, &*last.application_id, &*last.device), ("d", ":app:debug", "com.a", "AVD:P"));
        // 还没有运行过。
        assert!(Saved::of(&json::parse(r#"{"device":"d","variant":""}"#).unwrap()).last.is_empty());
    }
}
