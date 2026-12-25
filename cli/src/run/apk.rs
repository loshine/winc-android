//! 从构建结果中选出适合设备的 APK。

use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};

#[derive(PartialEq, Debug)]
pub struct Apk {
    pub application_id: String,
    pub file: PathBuf,
}

/// 读取 Android Gradle 插件写在 APK 旁边的说明。`abis` 是设备支持的架构，优先的在前。
pub fn read(folder: &Path, abis: &[String]) -> Result<Apk, String> {
    let metadata = metadata(folder)?;
    let id = metadata.get("applicationId").as_str().ok_or_else(|| format!("The app in {} has no application ID.", folder.display()))?;
    let output = choose(metadata.get("elements").items(), abis)
        .ok_or_else(|| format!("The app has no APK for the processor of this device ({}).", abis.join(", ")))?;
    Ok(Apk { application_id: id.to_owned(), file: folder.join(output) })
}

/// 构建出的全部 APK，拆分时有多个。
pub fn files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let metadata = metadata(folder)?;
    let names = metadata.get("elements").items().iter().filter_map(|element| element.get("outputFile").as_str());
    Ok(names.map(|name| folder.join(name)).collect())
}

fn metadata(folder: &Path) -> Result<Value, String> {
    let file = folder.join("output-metadata.json");
    let failed = |e: String| format!("Failed to read {} - {e}", file.display());
    let text = fs::read_to_string(&file).map_err(|e| failed(e.to_string()))?;
    json::parse(&text).map_err(|e| failed(e.to_string()))
}

/// 按架构拆分时选最合适的一个，没有时用包含所有架构的。
fn choose<'a>(elements: &'a [Value], abis: &[String]) -> Option<&'a str> {
    let rank = |element: &Value| {
        let filters = element.get("filters").items();
        let value = |filter: &Value| filter.get("value").as_str().unwrap_or_default().to_owned();
        match filters {
            [] => Some(abis.len()),
            [filter] if filter.get("filterType").as_str() == Some("ABI") => abis.iter().position(|abi| *abi == value(filter)),
            // 按屏幕密度拆分时，总会同时生成适合所有密度的 APK。
            _ => None,
        }
    };
    let ranked = elements.iter().filter_map(|element| Some((rank(element)?, element)));
    ranked.min_by_key(|(rank, _)| *rank)?.1.get("outputFile").as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_apks() {
        let element = |file: &str, filters: &str| format!(r#"{{"filters":[{filters}],"outputFile":"{file}"}}"#);
        let abi = |abi: &str| element(abi, &format!(r#"{{"filterType":"ABI","value":"{abi}"}}"#));
        let abis = ["arm64-v8a", "armeabi-v7a"].map(str::to_owned);
        let chosen = |elements: &[String]| {
            let elements = json::parse(&format!("[{}]", elements.join(","))).unwrap();
            choose(elements.items(), &abis).map(str::to_owned)
        };
        let density = element("hdpi", r#"{"filterType":"DENSITY","value":"hdpi"}"#);
        let all = element("all", "");
        assert_eq!(chosen(&[density, all.clone()]).as_deref(), Some("all"));
        assert_eq!(chosen(&[all.clone(), abi("armeabi-v7a"), abi("arm64-v8a")]).as_deref(), Some("arm64-v8a"));
        assert_eq!(chosen(&[abi("x86_64"), all]).as_deref(), Some("all"));
        assert_eq!(chosen(&[abi("x86_64")]), None);
    }
}
