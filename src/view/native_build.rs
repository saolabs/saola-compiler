//! `native-build`: biên dịch cả thư mục view của một context sang mã nguồn Swift (`platforms/apple/generated`, N3 §3.2).
//! Mỗi `.sao` (trừ `layouts/`) thành một struct đặt tên theo đường dẫn (`swift::view_struct_name`); layout `layouts.x` được giải qua
//! `layout::resolve` nếu có `layouts/x.sao`; CSS của dự án áp cho mọi view; `SaolaGenerated.swift` từ `dist-runtime.json` nếu có.
//! Tệp sinh ra mở đầu bằng `// Sinh bởi rust-saoc`: lần sau tệp không còn view tương ứng bị xoá, tệp viết tay (`*.native.swift`) không bao giờ bị đụng.
use super::swift::{compile_compose_css, compile_swiftui_css, routes_kotlin, routes_swift, view_struct_name};
use super::{parse_view, View};
use crate::source::platform::{self, Platform};
use crate::source::SourceSplitter;
use std::borrow::Cow;
use std::path::{Path, PathBuf};

const MARK: &str = "// Sinh bởi rust-saoc";
/// Tên trong `Report::failed` khi không dựng được `mod.rs` của bản desktop.
const DESKTOP_ENTRY: &str = "<desktop>";

#[derive(Debug, Default)]
pub struct Report {
    pub written: Vec<String>,
    pub removed: Vec<String>,
    /// (view, nội dung)
    pub warnings: Vec<(String, String)>,
    /// (view, lý do chưa hỗ trợ)
    pub failed: Vec<(String, String)>,
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(&p, ext, out)?;
        } else if p.extension().and_then(|x| x.to_str()) == Some(ext) {
            out.push(p);
        }
    }
    Ok(())
}

/// Cặp `x.native.sao` thay `x.sao` khi build native (như `.native.ts`): view/component chỉ chạy được trên web
/// (DOM, `contenteditable`, thư viện trình duyệt) có bản native cùng tên, cùng props; bản web bỏ qua `*.native.sao`.
///
/// `x.android.sao` chỉ dành cho Compose và thắng cả hai: dùng khi Android chưa chạy được bản native chung
/// (chẳng hạn màn nhập module TS, chỉ SwiftUI có cầu nối JS).
fn prefer_native(mut files: Vec<PathBuf>, android: bool) -> Vec<PathBuf> {
    let android_only: std::collections::HashSet<PathBuf> =
        files.iter().filter_map(|f| f.to_str()?.strip_suffix(".android.sao").map(str::to_string)).map(PathBuf::from).collect();
    if android {
        let shadowed = |f: &PathBuf| {
            f.to_str().and_then(|p| p.strip_suffix(".native.sao").or_else(|| p.strip_suffix(".sao"))).is_some_and(|b| {
                !b.ends_with(".android") && android_only.contains(Path::new(b))
            })
        };
        files.retain(|f| !shadowed(f));
    } else {
        files.retain(|f| !f.to_str().is_some_and(|p| p.ends_with(".android.sao")));
    }
    let paired: std::collections::HashSet<PathBuf> =
        files.iter().filter_map(|f| f.to_str()?.strip_suffix(".native.sao").map(|b| PathBuf::from(format!("{b}.sao")))).collect();
    files.into_iter().filter(|f| !paired.contains(f)).collect()
}

/// Đường dẫn view (`modules/chat/index`) của một tệp, bỏ đuôi `.native` của tệp cặp.
fn view_rel(views: &Path, f: &Path) -> PathBuf {
    let rel = f.strip_prefix(views).unwrap_or(f).with_extension("");
    match rel.to_str().and_then(|r| r.strip_suffix(".native").or_else(|| r.strip_suffix(".android"))) {
        Some(base) => PathBuf::from(base),
        None => rel,
    }
}

pub struct Options<'a> {
    pub views: &'a Path,
    pub out: &'a Path,
    pub css_files: &'a [PathBuf],
    /// (nội dung dist-runtime.json, context)
    pub runtime: Option<(&'a str, &'a str)>,
    /// `Some(package)` = đích Jetpack Compose (`*.kt`, N4); `None` = SwiftUI (`*.swift`)
    pub compose_package: Option<&'a str>,
    /// `Some((app_id, tiêu đề))` = đích Rust desktop (`*.rs` gọi `saolanative`)
    pub desktop: Option<(&'a str, &'a str)>,
}

/// Nền tảng mà một thư mục mã sinh phục vụ: một dự án Xcode cho cả iOS và macOS, một crate cho cả ba hệ desktop.
fn platforms(o: &Options) -> &'static [Platform] {
    if o.desktop.is_some() {
        &[Platform::Linux, Platform::Windows, Platform::Macos]
    } else if o.compose_package.is_some() {
        &[Platform::Android]
    } else {
        &[Platform::Ios, Platform::Macos]
    }
}

/// Một lượt dịch: các nền tảng dùng nó, điều cần báo, và mã sinh theo tên tệp.
type Build = (Vec<Platform>, Report, Vec<(String, String)>);

pub fn build_swiftui(o: &Options) -> Result<Report, String> {
    let ext = if o.desktop.is_some() { "rs" } else if o.compose_package.is_some() { "kt" } else { "swift" };
    let io = |e: std::io::Error| e.to_string();
    let all = platforms(o);
    let mut sources = Vec::new();
    walk(o.views, "sao", &mut sources).map_err(io)?;
    let texts: Vec<String> = sources.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    // nền tảng nào thấy mọi tệp y như nhau thì dùng chung một lượt dịch
    let mut groups: Vec<(Vec<Platform>, Vec<Option<Cow<str>>>)> = Vec::new();
    for &p in all {
        let seen: Vec<_> = texts.iter().map(|t| platform::select(t, p).ok()).collect();
        match groups.iter_mut().find(|(_, s)| *s == seen) {
            Some((platforms, _)) => platforms.push(p),
            None => groups.push((vec![p], seen)),
        }
    }
    let mut builds: Vec<Build> = Vec::new();
    for (platforms, _) in groups {
        let (report, files) = generate(o, platforms[0], ext)?;
        builds.push((platforms, report, files));
    }

    std::fs::create_dir_all(o.out).map_err(io)?;
    let mut report = Report { warnings: gathered(&builds, all, |r| &r.warnings), failed: gathered(&builds, all, |r| &r.failed), ..Report::default() };
    for (file, code) in merged(&builds, all, ext) {
        std::fs::write(o.out.join(&file), code).map_err(io)?;
        report.written.push(file);
    }
    // chưa dựng được `mod.rs` thì giữ nguyên bản cũ
    if report.failed.iter().any(|(view, _)| view == DESKTOP_ENTRY) {
        return Ok(report);
    }
    // dọn tệp sinh ra từ view đã bị xoá/đổi tên (chỉ tệp có dấu của compiler)
    for e in std::fs::read_dir(o.out).map_err(io)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(&format!(".{ext}")) && !name.ends_with(&format!(".native.{ext}")) && !report.written.contains(&name) {
            if std::fs::read_to_string(e.path()).is_ok_and(|t| t.starts_with(MARK)) {
                std::fs::remove_file(e.path()).map_err(io)?;
                report.removed.push(name);
            }
        }
    }
    report.warnings.sort();
    report.warnings.dedup();
    Ok(report)
}

/// Mã của mọi lượt gộp lại: tệp giống nhau ghi một bản; khác nhau thì mỗi bản nằm trong khối điều kiện của nền tảng dùng nó, nên
/// mở dự án build cho máy nào cũng ra đúng bản của máy đó.
fn merged(builds: &[Build], all: &[Platform], ext: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, Vec<(Vec<Platform>, &str)>)> = Vec::new();
    for (platforms, _, files) in builds {
        for (name, code) in files {
            let at = out.iter().position(|(n, _)| n == name).unwrap_or_else(|| {
                out.push((name.clone(), Vec::new()));
                out.len() - 1
            });
            match out[at].1.iter_mut().find(|(_, c)| c == code) {
                Some((on, _)) => on.extend(platforms),
                None => out[at].1.push((platforms.clone(), code)),
            }
        }
    }
    let one = |(name, versions): (String, Vec<(Vec<Platform>, &str)>)| {
        // `mod.rs` chỉ khác khi một view không dịch được ở một nền tảng, và khi đó lệnh đã báo lỗi
        if versions[0].0.len() == all.len() || name == "mod.rs" {
            let code = versions[0].1.to_string();
            return (name, code);
        }
        let mut code = format!("{MARK}, mỗi nền tảng một bản. Không sửa tay.\n");
        for (i, (on, version)) in versions.iter().enumerate() {
            let version = version.trim_end();
            code += &if ext == "rs" {
                let on: Vec<_> = on.iter().map(|p| format!("target_os = \"{}\"", p.name())).collect();
                format!("#[cfg(any({}))]\nmod platform {{\n{version}\n}}\n", on.join(", "))
            } else {
                let on: Vec<_> = on.iter().map(|p| if *p == Platform::Macos { "os(macOS)" } else { "os(iOS)" }).collect();
                format!("{} {}\n{version}\n", if i == 0 { "#if" } else { "#elseif" }, on.join(" || "))
            };
        }
        code += if ext == "rs" { "pub use platform::*;\n" } else { "#endif\n" };
        (name, code)
    };
    out.into_iter().map(one).collect()
}

/// Điều cần báo của mọi lượt; chỉ xảy ra ở vài nền tảng thì ghi tên chúng.
fn gathered(builds: &[Build], all: &[Platform], pick: fn(&Report) -> &Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(&(String, String), Vec<Platform>)> = Vec::new();
    for (platforms, report, _) in builds {
        for entry in pick(report) {
            match out.iter_mut().find(|(e, _)| *e == entry) {
                Some((_, on)) if on.ends_with(platforms) => {} // lặp trong cùng lượt
                Some((_, on)) => on.extend(platforms),
                None => out.push((entry, platforms.clone())),
            }
        }
    }
    let label = |on: &[Platform]| if on.len() == all.len() { String::new() } else { format!(" (chỉ khi build cho {})", platform::names(on)) };
    out.into_iter().map(|((view, text), on)| (view.clone(), format!("{text}{}", label(&on)))).collect()
}

/// Ghi đè nếu tên đã có: một view có thể sinh lại module script của nó.
fn put(files: &mut Vec<(String, String)>, name: String, code: String) {
    match files.iter_mut().find(|(n, _)| *n == name) {
        Some(file) => file.1 = code,
        None => files.push((name, code)),
    }
}

/// Dịch cả thư mục view như thể chỉ có `platform`; chưa ghi gì ra đĩa.
fn generate(o: &Options, platform: Platform, ext: &str) -> Result<(Report, Vec<(String, String)>), String> {
    let io = |e: std::io::Error| e.to_string();
    let splitter = SourceSplitter::on(platform);
    let mut css_texts = Vec::new();
    for f in o.css_files {
        css_texts.push(std::fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?);
    }
    let css: Vec<&str> = css_texts.iter().map(String::as_str).collect();
    let layouts_dir = o.views.join("layouts");
    let layout_error = std::cell::RefCell::new(None);
    let load = |n: &str| -> Option<View> {
        let rel = n.trim_start_matches("layouts.").replace('.', "/");
        let native = layouts_dir.join(format!("{rel}.native.sao"));
        let android = layouts_dir.join(format!("{rel}.android.sao"));
        let path = if o.compose_package.is_some() && android.is_file() {
            android
        } else if native.is_file() {
            native
        } else {
            layouts_dir.join(format!("{rel}.sao"))
        };
        let result = (|| -> Result<View, String> {
            let text = std::fs::read_to_string(&path).map_err(io)?;
            let parts = splitter.split(&text).map_err(|e| e.to_string())?;
            let (parts, decls, _) = super::swift::native_parts(&parts).map_err(|e| e.to_string())?;
            super::swift::register_layout_vars(n, &decls);
            super::swift::register_layout_script(n, &parts);
            parse_view(&parts.blade).map_err(|e| e.to_string())
        })();
        result.map_err(|e| *layout_error.borrow_mut() = Some(format!("{}: {e}", path.display()))).ok()
    };
    let mut files = Vec::new();
    walk(o.views, "sao", &mut files).map_err(io)?;
    let files = prefer_native(files, o.compose_package.is_some());
    let mut report = Report::default();
    let mut out: Vec<(String, String)> = Vec::new();
    // module TS/JS mà view nhập: dịch sang Swift/Kotlin chạy trên runtime JS (desktop chưa có)
    let _bridge = if o.desktop.is_none() { JsBridge::prepare(o, platform, &files, &mut report, &mut out)? } else { None };
    let mut compiled_views: Vec<String> = Vec::new();
    // bảng `<symbol>` của dự án (sprite SVG nằm ở layout hay view nào đó): `<svg><use href="#id">` tra vào đây
    if o.desktop.is_none() {
        let mut layout_files = Vec::new();
        let _ = walk(&layouts_dir, "sao", &mut layout_files);
        // sprite cũng hay nằm trong tài liệu HTML chung của mọi trang (`resources/views/_system/*.html`)
        let mut documents = Vec::new();
        let _ = walk(Path::new("resources/views/_system"), "html", &mut documents);
        let views = files.iter().chain(&layout_files).filter_map(|f| own_text(f, platform));
        let texts: Vec<String> = documents.iter().filter_map(|f| std::fs::read_to_string(f).ok()).chain(views).collect();
        super::swift::set_icon_symbols(texts.iter().map(String::as_str));
    }
    // khai báo prop của mọi view, để cha ép đối số về kiểu của con (view nào không đọc được thì bỏ qua: lỗi sẽ báo ở lượt biên dịch chính)
    if o.desktop.is_none() {
        for f in &files {
            let rel = view_rel(o.views, f);
            let name = view_struct_name(&rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "."));
            let registered = std::fs::read_to_string(f).ok().and_then(|t| splitter.split(&t).ok()).and_then(|parts| {
                let (_, decls, _) = super::swift::native_parts(&parts).ok()?;
                super::swift::register_component_props(&name, &decls);
                Some(())
            });
            let _ = registered;
        }
    }
    for f in files {
        let rel = view_rel(o.views, &f);
        let rel_s = rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, ".");
        if rel_s == "layouts" || rel_s.starts_with("layouts.") {
            continue;
        }
        let name = view_struct_name(&rel_s);
        let text = std::fs::read_to_string(&f).map_err(io)?;
        let parts = match splitter.split(&text) {
            Ok(p) => p,
            Err(e) => {
                report.failed.push((rel_s, e.to_string()));
                continue;
            }
        };
        super::jsmod::bridge::begin_view(&f);
        let loader: Option<&dyn Fn(&str) -> Option<View>> = layouts_dir.is_dir().then_some(&load as &dyn Fn(&str) -> Option<View>);
        let compiled = match o.compose_package {
            _ if o.desktop.is_some() => super::desktop::compile_desktop(&parts, &rel_s, loader, &css),
            Some(pkg) => compile_compose_css(&parts, &name, &f.to_string_lossy(), pkg, loader, &css),
            None => compile_swiftui_css(&parts, &name, &f.to_string_lossy(), loader, &css),
        };
        if let Some(reason) = layout_error.take() {
            report.failed.push((rel_s, reason));
            continue;
        }
        match compiled {
            Ok(view) => {
                // module của `<script setup>` dịch qua jsmod
                for sc in super::jsmod::bridge::take_scripts() {
                    report.warnings.extend(sc.warnings.into_iter().map(|w| (rel_s.clone(), w)));
                    put(&mut out, sc.file, sc.code);
                }
                let file = if o.desktop.is_some() { format!("{}.rs", super::desktop::module_name(&rel_s)) } else { format!("{name}.{ext}") };
                report.warnings.extend(view.warnings.into_iter().map(|w| (rel_s.clone(), w)));
                put(&mut out, file, view.code);
                compiled_views.push(rel_s);
            }
            Err(e) => report.failed.push((rel_s, e.to_string())),
        }
    }
    if let Some((id, title)) = o.desktop {
        let views: Vec<String> = compiled_views;
        let code = match super::desktop::app_module(o.runtime, &views, id, title) {
            Ok(code) => code,
            Err(reason) if !report.failed.is_empty() => {
                report.failed.push((DESKTOP_ENTRY.into(), reason));
                return Ok((report, out));
            }
            Err(reason) => return Err(reason),
        };
        put(&mut out, "mod.rs".into(), code);
    } else if let Some((json, ctx)) = o.runtime {
        let (json, missing) = without_missing_screens(json, ctx, &compiled_views)?;
        let json = json.as_str();
        if !missing.is_empty() && report.failed.is_empty() {
            report.warnings.push(("<route>".into(), format!("{} route không có màn hình native (view không nằm trong thư mục view): {}", missing.len(), missing.join(", "))));
        }
        let code = match o.compose_package {
            Some(pkg) => routes_kotlin(json, ctx, "dist-runtime.json", pkg)?,
            None => routes_swift(json, ctx, "dist-runtime.json")?,
        };
        put(&mut out, format!("SaolaGenerated.{ext}"), code);
    }
    let fonts: Vec<_> = super::uilib::fonts().into_iter().filter(|f| out.iter().any(|(_, code)| code.contains(&f.call(o.compose_package.is_some())))).collect();
    if !fonts.is_empty() {
        let code = o.compose_package.map_or_else(|| super::fonts::swift_file(&fonts), |pkg| super::fonts::kotlin_file(pkg, &fonts));
        put(&mut out, format!("SaolaFonts.{ext}"), code);
    }
    Ok((report, out))
}

/// Nội dung tệp `.sao` mà `platform` thấy; tệp hỏng thì bỏ qua, lượt biên dịch chính sẽ báo.
fn own_text(file: &Path, platform: Platform) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    platform::select(&text, platform).ok().map(Cow::into_owned)
}

/// Bỏ `component` của route có view không được biên dịch: bảng route không được gọi struct không tồn tại.
fn without_missing_screens(json: &str, context: &str, compiled: &[String]) -> Result<(String, Vec<String>), String> {
    let mut root: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("dist-runtime.json: {e}"))?;
    let have: std::collections::HashSet<String> = compiled.iter().map(|v| view_struct_name(v)).collect();
    let prefix = format!("{context}.");
    let mut missing = Vec::new();
    for route in root.get_mut(context).and_then(|c| c["routes"].as_array_mut()).into_iter().flatten() {
        let Some(component) = route["component"].as_str() else { continue };
        if !have.contains(&view_struct_name(component.strip_prefix(&prefix).unwrap_or(component))) {
            missing.push(route["name"].as_str().unwrap_or(component).to_string());
            route.as_object_mut().map(|r| r.remove("component"));
        }
    }
    Ok((root.to_string(), missing))
}

#[cfg(test)]
mod screen_tests {
    #[test]
    fn route_without_compiled_view_gets_no_screen() {
        let json = r#"{"app":{"routes":[{"name":"app.a","component":"app.pages.a"},{"name":"app.b","component":"app.pages.b"}]}}"#;
        let (out, missing) = super::without_missing_screens(json, "app", &["pages.a".into()]).unwrap();
        assert_eq!(missing, ["app.b"]);
        assert!(out.contains("app.pages.a") && !out.contains("app.pages.b"), "{out}");
    }
}

/// Giữ cầu nối module TS cài đặt trong lúc build; gỡ khi hết phạm vi.
struct JsBridge;

impl Drop for JsBridge {
    fn drop(&mut self) {
        super::jsmod::bridge::uninstall();
    }
}

impl JsBridge {
    /// Tìm gốc dự án TS (thư mục tổ tiên có `tsconfig.json`), gom module mà các view nhập, dịch cả đồ thị ra `JSM_*.swift`.
    fn prepare(o: &Options, platform: Platform, files: &[PathBuf], report: &mut Report, out: &mut Vec<(String, String)>) -> Result<Option<JsBridge>, String> {
        use super::jsmod::{bridge, project::{Graph, Project}};
        let root = o.views.canonicalize().unwrap_or_else(|_| o.views.to_path_buf()).ancestors().skip(1).find(|d| d.join("tsconfig.json").is_file()).map(Path::to_path_buf);
        let Some(root) = root else { return Ok(None) };
        let mut project = Project::new(&root);
        project.kotlin = o.compose_package.map(str::to_string);
        let mut entries: Vec<PathBuf> = Vec::new();
        for f in files {
            let Some(text) = own_text(f, platform) else { continue };
            let Ok(parts) = SourceSplitter::default().split(&text) else { continue };
            let lines: Vec<String> = parts.declarations.iter().filter_map(|d| super::imports::js_import_decl(d)).filter(|(_, type_only)| !type_only).map(|(l, _)| l).collect();
            let mut es = bridge::entries_of(&project, f, &lines);
            for sp in super::jsmod::dynamic_specs(&text) {
                if let Some(m) = project.module_file(f, &sp) {
                    es.push(m);
                }
            }
            for e in es {
                if !entries.contains(&e) {
                    entries.push(e);
                }
            }
        }
        let mut graph = Graph::default();
        project.translate_graph(&entries, &mut graph);
        for e in &graph.errors {
            report.warnings.push(("<module TS>".into(), e.clone()));
        }
        for (path, (ident, m)) in &graph.modules {
            let rel = path.strip_prefix(&project.root).unwrap_or(path).to_string_lossy().to_string();
            for w in &m.warnings {
                report.warnings.push((rel.clone(), w.clone()));
            }
            let ext = if o.compose_package.is_some() { "kt" } else { "swift" };
            put(out, format!("{ident}.{ext}"), m.code.clone());
        }
        bridge::install(project, graph);
        Ok(Some(JsBridge))
    }
}

/// Mọi `.css` dưới `dir`, theo thứ tự tên.
pub fn css_in(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut v = Vec::new();
    walk(dir, "css", &mut v)?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("saola-nb-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn view_imports_of_ts_modules_become_bridge_calls_and_the_module_is_translated() {
        let d = tmp("tsbridge");
        let views = d.join("resources/views");
        let out = d.join("gen");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(d.join("tsconfig.json"), r#"{ "compilerOptions": { "paths": { "@app/*": ["./resources/*"] } } }"#).unwrap();
        std::fs::write(d.join("resources/money.ts"), "export function money(n: number) { return n.toFixed(2) + ' đ'; }\nexport async function load() { return 1; }\nexport function dom() { return document.title; }").unwrap();
        std::fs::write(
            views.join("home.sao"),
            "@import { money, load } from '@app/money'\n@vars { price: number = 3 }\n<template>\n<p>{{ money(price) }}</p>\n</template>",
        )
        .unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package: None, desktop: None }).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let view = std::fs::read_to_string(out.join("Home.swift")).unwrap();
        assert!(view.contains("JSBridge.call(JSM_resources_money.ex(\"money\")"), "{view}");
        let module = std::fs::read_to_string(out.join("JSM_resources_money.swift")).unwrap();
        assert!(module.contains("g_money = JS2.fn(\"money\")"));
        assert!(r.warnings.iter().any(|(_, w)| w.contains("DOM `document`")), "{:?}", r.warnings);
        assert!(super::super::jsmod::bridge::lookup("money").is_none(), "cầu nối phải được gỡ sau build");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn common_and_context_names_resolve_without_paths_in_tsconfig() {
        for shared in ["_common", "_app"] {
            let d = tmp(&format!("names{shared}"));
            let views = d.join("resources/saola/app/views");
            std::fs::create_dir_all(&views).unwrap();
            std::fs::create_dir_all(d.join("resources/saola").join(shared)).unwrap();
            std::fs::create_dir_all(d.join("resources/saola/app/app")).unwrap();
            std::fs::write(d.join("tsconfig.json"), "{}").unwrap();
            std::fs::write(d.join("resources/saola").join(shared).join("money.ts"), "export function money(n: number) { return n.toFixed(2); }").unwrap();
            std::fs::write(d.join("resources/saola/app/app/api.ts"), "export function top(n: number) { return n + 1; }").unwrap();
            std::fs::write(views.join("home.sao"), "@import { money } from '@common/money'\n@import { top } from '@app/app/api'\n@props { price: number = 3 }\n<template>\n<p>{{ money(top(price)) }}</p>\n</template>").unwrap();
            let r = build_swiftui(&Options { views: &views, out: &d.join("gen"), css_files: &[], runtime: None, compose_package: None, desktop: None }).unwrap();
            assert!(r.failed.is_empty(), "{shared}: {:?}", r.failed);
            assert!(!r.warnings.iter().any(|(_, w)| w.contains("không tìm thấy") || w.contains("chưa có bản native")), "{shared}: {:?}", r.warnings);
            assert!(d.join(format!("gen/JSM_resources_saola_{shared}_money.swift")).is_file(), "{shared}: {:?}", std::fs::read_dir(d.join("gen")).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn compose_views_call_ts_modules_and_their_script_modules_are_kotlin() {
        let d = tmp("composebridge");
        let views = d.join("views");
        let out = d.join("gen");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(d.join("tsconfig.json"), "{}").unwrap();
        std::fs::write(views.join("sum.ts"), "export function sum(a: number) { return a + 1 }").unwrap();
        std::fs::write(views.join("sprite.sao"), "<script setup>\nfunction started() {}\n</script>\n<template>\n<svg><symbol id=\"i-menu\" viewBox=\"0 0 24 24\"><path d=\"M4 6h16\"></path></symbol></svg>\n<div @click() @keydown(go())><svg><use href=\"#i-menu\"></use></svg><select value=\"a\"><option value=\"a\">A</option><option value=\"b\">@if(true)B@else C@endif</option></select><input value=\"x\"><dialog></dialog></div>\n</template>").unwrap();
        std::fs::write(
            views.join("home.sao"),
            "@import { sum } from './sum'\n@state n: number = 1\n<script setup lang=\"ts\">\n    let t = 0;\n    function add(): void { t++; setN(sum(t)); }\n</script>\n<template>\n<button @click(add())>{{ sum(n) }}</button>\n</template>",
        )
        .unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package: Some("a.b"), desktop: None }).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let view = std::fs::read_to_string(out.join("Home.kt")).unwrap();
        assert!(view.contains("JSBridge.call(JSM_views_sum.ex(\"sum\")") && view.contains("JSScript({ JSM_script_Home.ex(\"__setup\") }"), "{view}");
        let script = std::fs::read_to_string(out.join("JSM_script_Home.kt")).unwrap();
        // sprite của dự án, vùng bấm không phải nút, `<select>` và sự kiện chỉ có trên web
        let sprite = std::fs::read_to_string(out.join("Sprite.kt")).unwrap();
        assert!(["SaolaIcon(\"i-menu\"", ".clickable(", "SaolaSelect(value = \"a\"", "SaolaOption(\"a\")", "SaolaOption(\"b\")", "SaolaField(value = \"x\")"].iter().all(|x| sprite.contains(x)), "{sprite}");
        assert!(["@keydown", "<dialog>", "`started()`"].iter().all(|x| r.warnings.iter().any(|(_, w)| w.contains(x))), "{:?}", r.warnings);
        assert!(script.contains("package a.b") && !script.contains("import SaolaNative"), "{script}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn script_outside_the_portable_subset_is_translated_into_its_own_swift_module() {
        let d = tmp("scriptmod");
        let views = d.join("views");
        let out = d.join("gen");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(d.join("tsconfig.json"), "{}").unwrap();
        std::fs::write(
            views.join("pick.sao"),
            "@vars { section: string = 'A' }\n@states { tab: string = 'x', count: number = 0 }\n<script setup lang=\"ts\">\n    let timer = 0;\n    const plain = (t: string) => t.toLowerCase();\n    function pick(k: string) { setTab(k); count = count + 1; timer++; document.title = k; }\n    async function mounted() { await Promise.resolve(); setCount(plain('AB').length + timer) }\n</script>\n<template>\n<button @click(pick('b'))>{{ tab }} {{ plain(section) }}</button>\n</template>",
        )
        .unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package: None, desktop: None }).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let view = std::fs::read_to_string(out.join("Pick.swift")).unwrap();
        assert!(view.contains("@StateObject private var __script = JSScript(setup: { JSM_script_Pick.ex(\"__setup\") }"), "{view}");
        assert!(view.contains("__script.bind(get:"));
        // biến xuất qua getter: gán lại sau khi script chạy (vd trong `mounted`) view vẫn thấy
        let script = std::fs::read_to_string(out.join("JSM_script_Pick.swift")).unwrap();
        assert!(script.contains("JS2.defineAccessor(") && script.contains("\"timer\""), "{script}");
        assert!(view.contains("JSBridge.call(__script.ex(\"pick\"), [SaolaValue(\"b\")])"));
        assert!(view.contains(".task { _ = try? await JSBridge.callAsync(__script.ex(\"mounted\"), []) }"));
        let module = std::fs::read_to_string(out.join("JSM_script_Pick.swift")).unwrap();
        assert!(module.contains("JS2.get(v___scope, \"count\")") && module.contains("try JS2.set(v___scope, \"count\""), "{module}");
        assert!(r.warnings.iter().any(|(_, w)| w.contains("DOM `document`")), "{:?}", r.warnings);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn layout_vars_come_from_extends_data_or_the_layout_default() {
        let d = tmp("layoutvars");
        let views = d.join("views");
        let out = d.join("gen");
        std::fs::create_dir_all(views.join("layouts")).unwrap();
        std::fs::write(
            views.join("layouts/shell.sao"),
            "@vars { section: string = 'home', side: boolean = true }\n<template>\n@block('content')\n<p>{{ section }}</p>\n@if(side)<p>side</p>@endif\n@endblock\n</template>",
        )
        .unwrap();
        std::fs::write(views.join("a.sao"), "<template>\n@extends('layouts.shell', {section: 'agents'})\n@block('content')\n@endblock\n</template>").unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package: None, desktop: None });
        // chỉ cần không còn lỗi "tên `section`": layout trả giá trị từ @extends / mặc định
        let r = r.unwrap();
        assert!(!r.failed.iter().any(|(_, why)| why.contains("tên `section`") || why.contains("tên `side`")), "{:?}", r.failed);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn desktop_reports_view_errors_when_no_route_compiles() {
        let d = tmp("desktop-errors");
        let views = d.join("views");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(views.join("bad.sao"), "@import { action } from './service'\n<template>\n<p>test</p>\n</template>").unwrap();
        let r = build_swiftui(&Options {
            views: &views, out: &d.join("gen"), css_files: &[],
            runtime: Some((r#"{"app":{"routes":[]}}"#, "app")),
            compose_package: None, desktop: Some(("ai.example", "Example")),
        }).unwrap();
        assert!(r.failed.iter().any(|(view, reason)| view == "bad" && reason.contains("./service")));
        assert!(r.failed.iter().any(|(view, _)| view == "<desktop>"));
        assert!(r.written.is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn builds_a_directory_reports_failures_and_cleans_stale_output() {
        let d = tmp("dir");
        let views = d.join("views");
        let out = d.join("gen");
        std::fs::create_dir_all(views.join("components")).unwrap();
        std::fs::create_dir_all(views.join("layouts")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(views.join("home.sao"), "<template>\n@extends('layouts.app')\n@block('content')\n<p>xin chào</p>\n@endblock\n</template>").unwrap();
        std::fs::write(views.join("layouts/app.sao"), "<template>\n<footer>@useBlock('content')</footer>\n</template>").unwrap();
        std::fs::write(views.join("components/card.sao"), "<template>\n<div>@children</div>\n</template>").unwrap();
        std::fs::write(views.join("bad.sao"), "<template>\n<canvas></canvas>\n</template>").unwrap();
        std::fs::write(out.join("Old.swift"), format!("{MARK} từ old.sao\n")).unwrap();
        std::fs::write(out.join("Hand.native.swift"), "// tay\n").unwrap();
        std::fs::write(out.join("Mine.swift"), "// của tôi\n").unwrap();
        let json = r#"{"web":{"routes":[{"name":"web.home","path":"/","component":"web.home"}],"href":{"links":{},"primary":"http://x"}}}"#;
        let css = d.join("a.css");
        std::fs::write(&css, "p { color: #123456 }").unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[css], runtime: Some((json, "web")), compose_package: None, desktop: None }).unwrap();
        assert_eq!(r.written, vec!["ComponentsCard.swift", "Home.swift", "SaolaGenerated.swift"]);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].1.contains("<canvas>"), "{:?}", r.failed);
        assert_eq!(r.removed, vec!["Old.swift"]);
        assert!(out.join("Hand.native.swift").exists() && out.join("Mine.swift").exists(), "không đụng tệp không phải của compiler");
        let home = std::fs::read_to_string(out.join("Home.swift")).unwrap();
        assert!(home.contains("struct Home: View") && home.contains("Color.sao(18, 52, 86)") && home.contains("Text(\"xin chào\")"), "{home}");
        assert!(std::fs::read_to_string(out.join("ComponentsCard.swift")).unwrap().contains("<Children: View>"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn native_pair_replaces_web_only_view() {
        let d = tmp("pair");
        let views = d.join("views");
        let out = d.join("gen");
        std::fs::create_dir_all(views.join("components")).unwrap();
        std::fs::write(views.join("components/editor.sao"), "<template>\n<canvas></canvas>\n</template>").unwrap();
        std::fs::write(views.join("components/editor.native.sao"), "<template>\n<p>bản native</p>\n</template>").unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package: None, desktop: None }).unwrap();
        assert!(r.failed.is_empty(), "bản web bị bỏ qua khi có cặp native: {:?}", r.failed);
        assert_eq!(r.written, vec!["ComponentsEditor.swift"]);
        assert!(std::fs::read_to_string(out.join("ComponentsEditor.swift")).unwrap().contains("bản native"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn android_variant_wins_for_compose_and_is_ignored_elsewhere() {
        let d = tmp("android-pair");
        let views = d.join("views");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(views.join("chat.sao"), "<template>\n<canvas></canvas>\n</template>").unwrap();
        std::fs::write(views.join("chat.native.sao"), "<template>\n<p>bản native</p>\n</template>").unwrap();
        std::fs::write(views.join("chat.android.sao"), "<template>\n<p>bản android</p>\n</template>").unwrap();
        for (compose_package, file, text) in [(None, "Chat.swift", "bản native"), (Some("app.gen"), "Chat.kt", "bản android")] {
            let out = d.join(file);
            let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: None, compose_package, desktop: None }).unwrap();
            assert!(r.failed.is_empty(), "{:?}", r.failed);
            assert!(std::fs::read_to_string(out.join(file)).unwrap().contains(text), "{file}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn platform_parts_become_conditional_code_in_one_output_directory() {
        let d = tmp("platforms");
        let views = d.join("views");
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(views.join("same.sao"), "<template>\n<p>chung</p>\n</template>").unwrap();
        std::fs::write(
            views.join("home.sao"),
            "@state n: number = 0\n<script setup lang=\"ts\">\nfunction up(): void { setN(n + 1); }\n</script>\n<script ios setup lang=\"ts\">\nfunction key(): string { return 'chạm'; }\n</script>\n<script setup=\"android,macos,linux,windows\" lang=\"ts\">\nfunction key(): string { return 'bấm'; }\n</script>\n<template>\n<button @click(up())>{{ key() }}</button>\n<ios><p>iPhone</p></ios>\n@only('macos')<p>Mac</p>@endonly\n@androidonly<p>Android</p>@endandroidonly\n<windows><p>Windows</p></windows>\n<web><p>trang web</p></web>\n</template>\n<style>p { color: #111111 }</style>\n<style ios>p { font-size: 31.5px }</style>\n<style macos>p { font-size: 37.5px }</style>",
        )
        .unwrap();
        let build = |out: &str, compose_package: Option<&str>, desktop: Option<(&str, &str)>| {
            let out = d.join(out);
            let runtime = desktop.is_some().then_some((r#"{"app":{"routes":[{"name":"app.home","path":"/","component":"app.home"}]}}"#, "app"));
            let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime, compose_package, desktop }).unwrap();
            assert!(r.failed.is_empty(), "{:?}", r.failed);
            move |file: &str| std::fs::read_to_string(out.join(file)).unwrap()
        };

        let swift = build("swift", None, None);
        assert!(!swift("Same.swift").contains("#if "), "view không có phần riêng thì giữ nguyên một bản");
        let home = swift("Home.swift");
        assert!(home.starts_with(MARK) && home.trim_end().ends_with("#endif"), "{home}");
        let (ios, mac) = home.split_once("#elseif os(macOS)\n").expect("hai bản");
        assert!(ios.contains("#if os(iOS)\n"), "{ios}");
        for (code, has, not) in [(ios, ["iPhone", "chạm", "31.5"], ["Mac\"", "bấm", "37.5"]), (mac, ["Mac\"", "bấm", "37.5"], ["iPhone", "chạm", "31.5"])] {
            assert!(has.iter().all(|x| code.contains(x)) && !not.iter().any(|x| code.contains(x)), "{code}");
            assert!(!["Android", "Windows", "trang web"].iter().any(|x| code.contains(x)), "{code}");
        }

        let home = build("kotlin", Some("a.b"), None)("Home.kt");
        assert!(home.contains("Android") && home.contains("bấm") && !["iPhone", "Mac\"", "Windows", "trang web"].iter().any(|x| home.contains(x)), "{home}");

        let rust = build("rust", None, Some(("a.b", "A")));
        let home = rust("home.rs");
        for os in ["linux", "windows", "macos"] {
            assert!(home.contains(&format!("#[cfg(any(target_os = \"{os}\"))]\nmod platform {{")), "{home}");
        }
        assert!(home.starts_with(MARK) && home.contains("pub use platform::*;") && !home.contains("iPhone"), "{home}");
        assert!(rust("mod.rs").contains("mod home;") && !rust("same.rs").contains("mod platform"));

        // lỗi chỉ có ở một nền tảng thì nói rõ nền tảng
        std::fs::write(views.join("same.sao"), "<template>\n<macos><canvas></canvas></macos><p>chung</p>\n</template>").unwrap();
        let r = build_swiftui(&Options { views: &views, out: &d.join("swift"), css_files: &[], runtime: None, compose_package: None, desktop: None }).unwrap();
        assert!(r.failed.len() == 1 && r.failed[0].1.contains("<canvas>") && r.failed[0].1.ends_with("(chỉ khi build cho macos)"), "{:?}", r.failed);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn packed_fonts_come_with_the_code_that_loads_them() {
        crate::view::uilib::test_library();
        let d = tmp("fonts");
        let (views, css) = (d.join("views"), d.join("a.css"));
        std::fs::create_dir_all(&views).unwrap();
        std::fs::write(views.join("home.sao"), "<template>\n<p>xin chào</p>\n</template>").unwrap();
        for (family, packed) in [("'Be Vietnam Pro', sans-serif", true), ("system-ui", false)] {
            std::fs::write(&css, format!("p {{ font-family: {family} }}")).unwrap();
            for (compose_package, file, load) in [(None, "SaolaFonts.swift", "\"be_vietnam_pro_bold.ttf\",\n"), (Some("app.gen"), "SaolaFonts.kt", "Triple(\"be_vietnam_pro_medium_italic.ttf\", 500, true)")] {
                let out = d.join("gen");
                let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[css.clone()], runtime: None, compose_package, desktop: None }).unwrap();
                assert_eq!(r.written.iter().any(|f| f == file), packed, "{:?}", r.written);
                // đổi sang phông hệ thống thì tệp nạp phông của lần trước bị dọn
                assert_eq!(std::fs::read_to_string(out.join(file)).is_ok_and(|t| t.starts_with(MARK) && t.contains(load)), packed);
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn compose_target_writes_kt_files_and_only_cleans_its_own_extension() {
        let d = tmp("kt");
        let (views, out) = (d.join("views"), d.join("gen"));
        std::fs::create_dir_all(&views).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(views.join("home.sao"), "<template>\n<p>xin chào</p>\n</template>").unwrap();
        std::fs::write(out.join("Old.kt"), format!("{MARK} từ old.sao\n")).unwrap();
        std::fs::write(out.join("Keep.swift"), format!("{MARK} từ swift\n")).unwrap();
        std::fs::write(out.join("Hand.native.kt"), "// tay\n").unwrap();
        let json = r#"{"web":{"routes":[{"name":"web.home","path":"/","component":"web.home"}],"href":{"links":{},"primary":"http://x"}}}"#;
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[], runtime: Some((json, "web")), compose_package: Some("app.gen"), desktop: None }).unwrap();
        assert_eq!(r.written, vec!["Home.kt", "SaolaGenerated.kt"]);
        assert_eq!(r.removed, vec!["Old.kt"]);
        assert!(out.join("Keep.swift").exists() && out.join("Hand.native.kt").exists());
        assert!(std::fs::read_to_string(out.join("Home.kt")).unwrap().contains("package app.gen"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
