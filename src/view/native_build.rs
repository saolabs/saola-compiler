//! `native-build`: biên dịch cả thư mục view của một context sang mã nguồn Swift (`platforms/apple/generated`, N3 §3.2).
//! Mỗi `.sao` (trừ `layouts/`) thành một struct đặt tên theo đường dẫn (`swift::view_struct_name`); layout `layouts.x` được giải qua
//! `layout::resolve` nếu có `layouts/x.sao`; CSS của dự án áp cho mọi view; `SaolaGenerated.swift` từ `dist-runtime.json` nếu có.
//! Tệp sinh ra mở đầu bằng `// Sinh bởi rust-saoc`: lần sau tệp không còn view tương ứng bị xoá, tệp viết tay (`*.native.swift`) không bao giờ bị đụng.
use super::swift::{compile_compose_css, compile_swiftui_css, routes_kotlin, routes_swift, view_struct_name};
use super::{parse_view, View};
use crate::source::SourceSplitter;
use std::path::{Path, PathBuf};

const MARK: &str = "// Sinh bởi rust-saoc";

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
fn prefer_native(files: Vec<PathBuf>) -> Vec<PathBuf> {
    let paired: std::collections::HashSet<PathBuf> =
        files.iter().filter_map(|f| f.to_str()?.strip_suffix(".native.sao").map(|b| PathBuf::from(format!("{b}.sao")))).collect();
    files.into_iter().filter(|f| !paired.contains(f)).collect()
}

/// Đường dẫn view (`modules/chat/index`) của một tệp, bỏ đuôi `.native` của tệp cặp.
fn view_rel(views: &Path, f: &Path) -> PathBuf {
    let rel = f.strip_prefix(views).unwrap_or(f).with_extension("");
    match rel.to_str().and_then(|r| r.strip_suffix(".native")) {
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

pub fn build_swiftui(o: &Options) -> Result<Report, String> {
    let ext = if o.desktop.is_some() { "rs" } else if o.compose_package.is_some() { "kt" } else { "swift" };
    let io = |e: std::io::Error| e.to_string();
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
        let path = if native.is_file() { native } else { layouts_dir.join(format!("{rel}.sao")) };
        let result = (|| -> Result<View, String> {
            let text = std::fs::read_to_string(&path).map_err(io)?;
            let parts = SourceSplitter::default().split(&text).map_err(|e| e.to_string())?;
            let (parts, decls, _) = super::swift::native_parts(&parts).map_err(|e| e.to_string())?;
            super::swift::register_layout_vars(n, &decls);
            super::swift::register_layout_script(n, &parts);
            parse_view(&parts.blade).map_err(|e| e.to_string())
        })();
        result.map_err(|e| *layout_error.borrow_mut() = Some(format!("{}: {e}", path.display()))).ok()
    };
    let mut files = Vec::new();
    walk(o.views, "sao", &mut files).map_err(io)?;
    let files = prefer_native(files);
    std::fs::create_dir_all(o.out).map_err(io)?;
    let mut report = Report::default();
    let mut keep: Vec<String> = Vec::new();
    // module TS/JS mà view nhập: dịch sang Swift (chỉ đích SwiftUI; Kotlin/desktop chưa có runtime JS)
    let _bridge = if o.compose_package.is_none() && o.desktop.is_none() { JsBridge::prepare(o, &files, &mut report, &mut keep)? } else { None };
    let mut compiled_views: Vec<String> = Vec::new();
    // bảng `<symbol>` của dự án (sprite SVG nằm ở layout hay view nào đó): `<svg><use href="#id">` tra vào đây
    if o.compose_package.is_none() && o.desktop.is_none() {
        let mut layout_files = Vec::new();
        let _ = walk(&layouts_dir, "sao", &mut layout_files);
        // sprite cũng hay nằm trong tài liệu HTML chung của mọi trang (`resources/views/_system/*.html`)
        let mut documents = Vec::new();
        let _ = walk(Path::new("resources/views/_system"), "html", &mut documents);
        let texts: Vec<String> = documents.iter().chain(files.iter()).chain(&layout_files).filter_map(|f| std::fs::read_to_string(f).ok()).collect();
        super::swift::set_icon_symbols(texts.iter().map(String::as_str));
    }
    // khai báo prop của mọi view, để cha ép đối số về kiểu của con (view nào không đọc được thì bỏ qua: lỗi sẽ báo ở lượt biên dịch chính)
    if o.desktop.is_none() {
        for f in &files {
            let rel = view_rel(o.views, f);
            let name = view_struct_name(&rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "."));
            let registered = std::fs::read_to_string(f).ok().and_then(|t| SourceSplitter::default().split(&t).ok()).and_then(|parts| {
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
        let parts = match SourceSplitter::default().split(&text) {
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
            Ok(out) => {
                // module Swift của `<script setup>` dịch qua jsmod (chỉ đích SwiftUI)
                for sc in super::jsmod::bridge::take_scripts() {
                    std::fs::write(o.out.join(&sc.file), sc.code).map_err(io)?;
                    report.warnings.extend(sc.warnings.into_iter().map(|w| (rel_s.clone(), w)));
                    report.written.push(sc.file.clone());
                    keep.push(sc.file);
                }
                let file = if o.desktop.is_some() { format!("{}.rs", super::desktop::module_name(&rel_s)) } else { format!("{name}.{ext}") };
                std::fs::write(o.out.join(&file), out.code).map_err(io)?;
                report.warnings.extend(out.warnings.into_iter().map(|w| (rel_s.clone(), w)));
                report.written.push(file.clone());
                keep.push(file);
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
                report.failed.push(("<desktop>".into(), reason));
                return Ok(report);
            }
            Err(reason) => return Err(reason),
        };
        std::fs::write(o.out.join("mod.rs"), code).map_err(io)?;
        report.written.push("mod.rs".into());
        keep.push("mod.rs".into());
    } else if let Some((json, ctx)) = o.runtime {
        let code = match o.compose_package {
            Some(pkg) => routes_kotlin(json, ctx, "dist-runtime.json", pkg)?,
            None => routes_swift(json, ctx, "dist-runtime.json")?,
        };
        let file = format!("SaolaGenerated.{ext}");
        std::fs::write(o.out.join(&file), code).map_err(io)?;
        report.written.push(file.clone());
        keep.push(file);
    }
    // dọn tệp sinh ra từ view đã bị xoá/đổi tên (chỉ tệp có dấu của compiler)
    for e in std::fs::read_dir(o.out).map_err(io)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(&format!(".{ext}")) && !name.ends_with(&format!(".native.{ext}")) && !keep.contains(&name) {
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

/// Giữ cầu nối module TS cài đặt trong lúc build; gỡ khi hết phạm vi.
struct JsBridge;

impl Drop for JsBridge {
    fn drop(&mut self) {
        super::jsmod::bridge::uninstall();
    }
}

impl JsBridge {
    /// Tìm gốc dự án TS (thư mục tổ tiên có `tsconfig.json`), gom module mà các view nhập, dịch cả đồ thị, ghi `JSM_*.swift`.
    fn prepare(o: &Options, files: &[PathBuf], report: &mut Report, keep: &mut Vec<String>) -> Result<Option<JsBridge>, String> {
        use super::jsmod::{bridge, project::{Graph, Project}};
        let root = o.views.canonicalize().unwrap_or_else(|_| o.views.to_path_buf()).ancestors().skip(1).find(|d| d.join("tsconfig.json").is_file()).map(Path::to_path_buf);
        let Some(root) = root else { return Ok(None) };
        let project = Project::new(&root);
        let mut entries: Vec<PathBuf> = Vec::new();
        for f in files {
            let Ok(text) = std::fs::read_to_string(f) else { continue };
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
        let io = |e: std::io::Error| e.to_string();
        for e in &graph.errors {
            report.warnings.push(("<module TS>".into(), e.clone()));
        }
        for (path, (ident, m)) in &graph.modules {
            let rel = path.strip_prefix(&project.root).unwrap_or(path).to_string_lossy().to_string();
            for w in &m.warnings {
                report.warnings.push((rel.clone(), w.clone()));
            }
            let file = format!("{ident}.swift");
            std::fs::write(o.out.join(&file), &m.code).map_err(io)?;
            report.written.push(file.clone());
            keep.push(file);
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
