//! `native-build`: biên dịch cả thư mục view của một context sang mã nguồn Swift (`platforms/ios/generated`, N3 §3.2).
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

pub struct Options<'a> {
    pub views: &'a Path,
    pub out: &'a Path,
    pub css_files: &'a [PathBuf],
    /// (nội dung dist-runtime.json, context)
    pub runtime: Option<(&'a str, &'a str)>,
    /// `Some(package)` = đích Jetpack Compose (`*.kt`, N4); `None` = SwiftUI (`*.swift`)
    pub compose_package: Option<&'a str>,
    /// `Some((app_id, tiêu đề))` = đích Rust desktop (`*.rs` gọi `saolakit`)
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
    let load = |n: &str| -> Option<View> {
        let rel = n.trim_start_matches("layouts.").replace('.', "/");
        let text = std::fs::read_to_string(layouts_dir.join(format!("{rel}.sao"))).ok()?;
        parse_view(&SourceSplitter::default().split(&text).ok()?.blade).ok()
    };
    let mut files = Vec::new();
    walk(o.views, "sao", &mut files).map_err(io)?;
    std::fs::create_dir_all(o.out).map_err(io)?;
    let mut report = Report::default();
    let mut keep: Vec<String> = Vec::new();
    let mut compiled_views: Vec<String> = Vec::new();
    for f in files {
        let rel = f.strip_prefix(o.views).unwrap_or(&f).with_extension("");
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
        let loader: Option<&dyn Fn(&str) -> Option<View>> = layouts_dir.is_dir().then_some(&load as &dyn Fn(&str) -> Option<View>);
        let compiled = match o.compose_package {
            _ if o.desktop.is_some() => super::desktop::compile_desktop(&parts, &rel_s, loader, &css),
            Some(pkg) => compile_compose_css(&parts, &name, &f.to_string_lossy(), pkg, loader, &css),
            None => compile_swiftui_css(&parts, &name, &f.to_string_lossy(), loader, &css),
        };
        match compiled {
            Ok(out) => {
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
        let code = super::desktop::app_module(o.runtime, &views, id, title)?;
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
        std::fs::write(views.join("bad.sao"), "<template>\n<table></table>\n</template>").unwrap();
        std::fs::write(out.join("Old.swift"), format!("{MARK} từ old.sao\n")).unwrap();
        std::fs::write(out.join("Hand.native.swift"), "// tay\n").unwrap();
        std::fs::write(out.join("Mine.swift"), "// của tôi\n").unwrap();
        let json = r#"{"web":{"routes":[{"name":"web.home","path":"/","component":"web.home"}],"href":{"links":{},"primary":"http://x"}}}"#;
        let css = d.join("a.css");
        std::fs::write(&css, "p { color: #123456 }").unwrap();
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[css], runtime: Some((json, "web")), compose_package: None, desktop: None }).unwrap();
        assert_eq!(r.written, vec!["ComponentsCard.swift", "Home.swift", "SaolaGenerated.swift"]);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].1.contains("<table>"), "{:?}", r.failed);
        assert_eq!(r.removed, vec!["Old.swift"]);
        assert!(out.join("Hand.native.swift").exists() && out.join("Mine.swift").exists(), "không đụng tệp không phải của compiler");
        let home = std::fs::read_to_string(out.join("Home.swift")).unwrap();
        assert!(home.contains("struct Home: View") && home.contains("Color.sao(18, 52, 86)") && home.contains("Text(\"xin chào\")"), "{home}");
        assert!(std::fs::read_to_string(out.join("ComponentsCard.swift")).unwrap().contains("<Children: View>"));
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
