//! Thư viện component (`@use saolaui::actions::Button`): nạp manifest `saola-ui.json` của một crate có
//! `[package.metadata.saola].ui`, tra component theo đường `nhóm::Tên` hoặc tên xuất ở gốc, kiểm prop theo spec.
//!
//! Nguồn đăng ký (theo thứ tự): `register()` (cờ `--ui-lib=tên=gốc` của rust-saoc), rồi biến môi trường
//! `SAOLA_UI_LIBS` trỏ tới `storage/saola/ui-libraries.json` do saola-kit ghi (`{ "saolaui": { "root": "…" } }`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::Value;

use super::fonts::{self, FontFamily};

/// Kiểu prop theo spec; quyết định kiểu tham số ở Swift/Kotlin/Rust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropTy {
    Str,
    Bool,
    Num,
    /// Giá trị tuỳ ý (`params`, mảng, object): `SaolaValue` trên native.
    Any,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    pub ty: PropTy,
    /// `enum`: các giá trị hợp lệ (kiểm khi giá trị là chữ tĩnh).
    pub values: Vec<String>,
    /// `object`: các khoá hợp lệ (`{ "surface": "color", "dark": { … } }`, khoá có object bên trong là object lồng); `Null` = nhận mọi khoá.
    pub keys: Value,
    /// Không có mặc định và không `optional`: thiếu là lỗi.
    pub required: bool,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub library: String,
    /// `actions::Button`
    pub path: String,
    pub name: String,
    /// Tên view `.sao` của bản web (`saolaui.actions.Button`), cũng là đường dẫn trong `@include`.
    pub view: String,
    /// Ký hiệu bản cài native; rỗng khi thư viện không có bản cho đích đó.
    pub swift: String,
    pub kotlin: String,
    pub rust: String,
    pub props: Vec<Prop>,
    /// Sự kiện và kiểu dữ liệu đi kèm (`None` = không có).
    pub events: Vec<(String, Option<PropTy>)>,
    pub slots: Vec<String>,
    pub layout_props: bool,
    /// Vai của spec (`text`, `strong`, `emphasis`, `link`, `button`…): component chữ dựng nội dung thành một chuỗi/`spans`.
    pub role: String,
}

impl Component {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn event(&self, name: &str) -> Option<&(String, Option<PropTy>)> {
        self.events.iter().find(|(n, _)| n == name)
    }
}

#[derive(Debug)]
pub struct Library {
    pub name: String,
    /// Tiền tố gốc trong manifest: view của chính thư viện vẫn `@use` tên này khi dự án đổi tên nó (`sao.config.json` `ui`).
    declared: String,
    pub root: PathBuf,
    /// `nhóm::Tên` → component
    components: HashMap<String, Arc<Component>>,
    /// tên ở gốc (`Button`) → `nhóm::Tên`
    exports: HashMap<String, String>,
    /// Bộ prop bố cục ngoài (§6.3), theo thứ tự tham số của `SUILayoutProps`.
    pub layout_props: Vec<String>,
    /// Bí danh khoảng cách (`md` → 16).
    pub space: HashMap<String, f64>,
    /// Module Swift (`import SaolaUI`) và package Kotlin (`import dev.saola.ui.*`) của bản cài native.
    pub swift_module: Option<String>,
    pub kotlin_package: Option<String>,
    /// Họ phông thư viện đóng gói (`fonts` của manifest).
    pub(crate) fonts: Vec<Arc<FontFamily>>,
}

impl Library {
    pub fn component(&self, path: &str) -> Option<Arc<Component>> {
        let key = self.exports.get(path).map(String::as_str).unwrap_or(path);
        self.components.get(key).cloned()
    }

    /// Tên component có cùng thư mục (gợi ý khi gõ sai).
    fn names_in(&self, group: &str) -> Vec<String> {
        let mut v: Vec<String> = self.components.values().filter(|c| c.path.rsplit_once("::").map(|(g, _)| g) == Some(group) || group.is_empty() && self.exports.contains_key(&c.name)).map(|c| c.name.clone()).collect();
        v.sort();
        v
    }

    pub fn load(name: &str, root: &Path) -> Result<Library, String> {
        let manifest_path = [format!("{name}.json"), "saola-ui.json".into()].iter().map(|f| root.join(f)).find(|p| p.is_file()).ok_or_else(|| format!("thư viện `{name}`: không thấy manifest trong {}", root.display()))?;
        let m: Value = read_json(&manifest_path)?;
        let spec_version = m["specVersion"].as_u64().unwrap_or(0);
        if spec_version != 1 {
            return Err(format!("thư viện `{name}`: manifest specVersion {spec_version}, compiler này chỉ đọc 1 (nâng saola-compiler hoặc dùng bản thư viện cũ hơn)"));
        }
        let mut components = HashMap::new();
        let mut exports: HashMap<String, String> = m["exports"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default();
        for (key, entry) in m["components"].as_object().ok_or_else(|| format!("{}: thiếu `components`", manifest_path.display()))? {
            if !key.contains("::") {
                // manifest cũ: tên gốc lặp lại cả mục
                if let Some(g) = entry["group"].as_str() {
                    exports.insert(key.clone(), format!("{g}::{key}"));
                }
                continue;
            }
            let spec_rel = entry["spec"].as_str().ok_or_else(|| format!("{key}: thiếu `spec`"))?;
            let spec = read_json(&root.join(spec_rel))?;
            components.insert(key.clone(), Arc::new(component(name, key, entry, &spec)?));
        }
        let layout_props = m["layoutProps"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
        let space = m["space"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect()).unwrap_or_default();
        let text = |k: &str| m[k].as_str().map(String::from);
        let fonts: Vec<PathBuf> = m["fonts"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(|f| root.join(f)).collect();
        Ok(Library { fonts: fonts::read(&fonts), name: name.to_string(), declared: text("library").unwrap_or_else(|| name.to_string()), root: root.to_path_buf(), components, exports, layout_props, space, swift_module: text("swiftModule"), kotlin_package: text("kotlinPackage") })
    }
}

fn read_json(p: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("đọc {}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

fn prop_ty(t: &str) -> PropTy {
    match t {
        "string" | "enum" | "icon" | "color" | "route" | "url" | "space" | "dimension" => PropTy::Str,
        "boolean" => PropTy::Bool,
        "number" | "integer" => PropTy::Num,
        _ => PropTy::Any,
    }
}

fn component(lib: &str, key: &str, entry: &Value, spec: &Value) -> Result<Component, String> {
    let symbol = |target: &str| entry["targets"][target]["symbol"].as_str().unwrap_or_default().to_string();
    let s = |v: &Value, what: &str| v.as_str().map(String::from).ok_or_else(|| format!("{key}: thiếu `{what}`"));
    let mut props = Vec::new();
    if let Some(o) = spec["props"].as_object() {
        for (n, p) in o {
            let ty = prop_ty(p["type"].as_str().unwrap_or("any"));
            let values = p["values"].as_array().map(|a| a.iter().map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).collect()).unwrap_or_default();
            let required = p.get("default").is_none() && p["optional"].as_bool() != Some(true) && p["required"].as_bool() != Some(false);
            props.push(Prop { name: n.clone(), ty, values, keys: p["keys"].clone(), required });
        }
    }
    let events = spec["events"].as_object().map(|o| o.iter().map(|(n, e)| (n.clone(), e["payload"].as_str().map(prop_ty))).collect()).unwrap_or_default();
    let slots = spec["slots"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    Ok(Component {
        library: lib.to_string(),
        path: key.to_string(),
        name: s(&entry["name"], "name")?,
        // theo tên trong dự án, không theo `saoView` của manifest: saola-kit và builder đặt view thư viện dưới tên đó
        view: format!("{lib}.{}", key.replace("::", ".")),
        swift: symbol("swift"),
        kotlin: symbol("kotlin"),
        rust: symbol("rust"),
        props,
        events,
        slots,
        layout_props: spec["layoutProps"].as_bool() != Some(false),
        role: spec["role"].as_str().unwrap_or_default().to_string(),
    })
}

fn registry() -> &'static RwLock<HashMap<String, Arc<Library>>> {
    static R: OnceLock<RwLock<HashMap<String, Arc<Library>>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Đăng ký thư viện `name` với gốc tài nguyên `root` (thư mục chứa manifest).
pub fn register(name: &str, root: &Path) -> Result<(), String> {
    let lib = Library::load(name, root)?;
    registry().write().unwrap().insert(name.to_string(), Arc::new(lib));
    Ok(())
}

/// `tên=gốc` của cờ `--ui-lib`.
pub fn register_flag(v: &str) -> Result<(), String> {
    let (name, root) = v.split_once('=').ok_or_else(|| format!("--ui-lib nhận `tên=thư_mục`, không phải `{v}`"))?;
    register(name.trim(), Path::new(root.trim()))
}

/// Nạp `ui-libraries.json` (`{ "tên": { "root": "…" } }`).
pub fn register_file(path: &Path) -> Result<(), String> {
    let v = read_json(path)?;
    for (name, e) in v.as_object().ok_or_else(|| format!("{}: phải là object", path.display()))? {
        let root = e["root"].as_str().ok_or_else(|| format!("{}: `{name}` thiếu `root`", path.display()))?;
        register(name, Path::new(root))?;
    }
    Ok(())
}

fn env_loaded() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        if let Ok(p) = std::env::var("SAOLA_UI_LIBS") {
            if !p.trim().is_empty() {
                if let Err(e) = register_file(Path::new(p.trim())) {
                    eprintln!("cảnh báo: SAOLA_UI_LIBS: {e}");
                }
            }
        }
    });
}

pub fn library(name: &str) -> Option<Arc<Library>> {
    env_loaded();
    let libs = registry().read().unwrap();
    libs.get(name).or_else(|| libs.values().find(|l| l.declared == name)).cloned()
}

/// Mọi họ phông có trong gói app, theo thứ tự tên thư viện.
pub(crate) fn fonts() -> Vec<Arc<FontFamily>> {
    env_loaded();
    let libs = registry().read().unwrap();
    let mut sorted: Vec<_> = libs.values().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    sorted.into_iter().flat_map(|l| l.fonts.iter().cloned()).collect()
}

thread_local! {
    static LIBRARY_VIEW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Báo view sắp dịch là view `.sao` của một thư viện: theo khoá view (`saolaui.foundation.Em`) hoặc theo tệp nằm trong
/// gốc thư viện. View thư viện được chuẩn hoá khoảng trắng chặt hơn (component inline không kéo theo dấu cách), view dự án
/// giữ đúng đầu ra của compiler PHP.
pub fn mark_source(file: Option<&Path>, view_path: Option<&str>) {
    env_loaded();
    let libs = registry().read().unwrap();
    let by_name = view_path.and_then(|v| v.split('.').next()).is_some_and(|n| libs.contains_key(n));
    let by_file = file.and_then(|f| f.canonicalize().ok()).is_some_and(|f| libs.values().any(|l| l.root.canonicalize().is_ok_and(|r| f.starts_with(r))));
    LIBRARY_VIEW.with(|c| c.set(by_name || by_file));
}

pub(crate) fn in_library_view() -> bool {
    LIBRARY_VIEW.with(|c| c.get())
}

/// Component theo tên view web (`saolaui.actions.Button`): cầu nối từ `@include` về component thư viện ở emitter native.
pub fn by_view(view: &str) -> Option<(Arc<Library>, Arc<Component>)> {
    env_loaded();
    let lib_name = view.split('.').next()?;
    let lib = registry().read().unwrap().get(lib_name).cloned()?;
    let c = lib.components.values().find(|c| c.view == view).cloned()?;
    Some((lib, c))
}

/// Tra `lib::a::b::Tên`; lỗi nói rõ thiếu thư viện hay thiếu component.
pub fn resolve(lib: &str, path: &str) -> Result<Arc<Component>, String> {
    let Some(l) = library(lib) else {
        return Err(format!(
            "không biết thư viện `{lib}` (@use {lib}::{path}): thêm crate vào Cargo.toml rồi build qua saola-kit, hoặc truyền --ui-lib={lib}=<thư mục chứa saola-ui.json>"
        ));
    };
    l.component(path).ok_or_else(|| {
        let group = path.rsplit_once("::").map_or("", |(g, _)| g);
        let names = l.names_in(group);
        format!("`{lib}::{path}` không có trong thư viện {lib}{}", if names.is_empty() { String::new() } else { format!(" (cùng chỗ có: {})", names.join(", ")) })
    })
}

/// Giá trị khoảng cách (`md`, `16`, `16px`) → px; `None` nếu không hiểu.
pub fn space_px(lib: &Library, v: &str) -> Option<f64> {
    let v = v.trim();
    lib.space.get(v).copied().or_else(|| v.strip_suffix("px").unwrap_or(v).parse().ok())
}

#[cfg(test)]
pub(crate) fn test_library() {
    // dùng thư viện thật trong workspace nếu có, để test bám đúng manifest đang phát hành
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../saola-ui");
    if library("saolaui").is_none() {
        register("saolaui", &root).expect("saola-ui");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_manifest_and_specs() {
        test_library();
        let b = resolve("saolaui", "Button").unwrap();
        assert_eq!(b.path, "actions::Button");
        assert_eq!(b.view, "saolaui.actions.Button");
        assert_eq!(b.swift, "SUIButton");
        assert_eq!(b.props[0].name, "variant");
        assert!(b.event("click").is_some());
        assert!(resolve("saolaui", "actions::Button").is_ok());
        let e = resolve("saolaui", "actions::Buton").unwrap_err();
        assert!(e.contains("Button") && e.contains("Link"), "{e}");
        assert!(resolve("nope", "X").unwrap_err().contains("--ui-lib"));
        assert_eq!(by_view("saolaui.layout.Stack").unwrap().1.name, "Stack");
    }

    /// Thư viện của người dùng: chỉ có bản web, và dự án đặt tên khác (`sao.config.json` `{ "ui": { "kit": "acme-ui" } }`).
    #[test]
    fn third_party_library_web_only_and_renamed() {
        let root = std::env::temp_dir().join(format!("saoc-uilib-{}", std::process::id()));
        std::fs::create_dir_all(root.join("spec")).unwrap();
        std::fs::write(root.join("spec/Tag.json"), r#"{"name":"Tag","role":"text","props":{"label":{"type":"string"}},"layoutProps":false}"#).unwrap();
        std::fs::write(
            root.join("saola-ui.json"),
            r#"{"specVersion":1,"library":"acmeui","exports":{"Tag":"data::Tag"},"components":{"data::Tag":{"name":"Tag","group":"data","saoView":"acmeui.data.Tag","spec":"spec/Tag.json","targets":{"web":{"sao":"sao/data/Tag.sao"}}}}}"#,
        )
        .unwrap();
        register("acmekit", &root).unwrap();
        let c = resolve("acmekit", "Tag").unwrap();
        assert_eq!((c.view.as_str(), c.swift.as_str()), ("acmekit.data.Tag", ""));
        assert!(by_view("acmekit.data.Tag").is_some());
        // view của chính thư viện gọi nhau bằng tiền tố gốc
        assert_eq!(resolve("acmeui", "data::Tag").unwrap().view, "acmekit.data.Tag");
        let src = "@use acmekit::Tag\n<template><div><Tag label=\"x\" /></div></template>";
        let parts = crate::source::SourceSplitter::default().split(src).unwrap();
        let e = crate::view::swift::compile_swiftui(&parts, "Demo", "demo.sao", None).unwrap_err().to_string();
        assert!(e.contains("acmekit::data::Tag") && e.contains("SwiftUI"), "{e}");
        std::fs::remove_dir_all(&root).ok();
    }
}
