//! `native-build`: biên dịch cả thư mục view của một context sang mã nguồn Swift (`platforms/ios/generated`, N3 §3.2).
//! Mỗi `.sao` (trừ `layouts/`) thành một struct đặt tên theo đường dẫn (`swift::view_struct_name`); layout `layouts.x` được giải qua
//! `layout::resolve` nếu có `layouts/x.sao`; CSS của dự án áp cho mọi view; `SaolaGenerated.swift` từ `dist-runtime.json` nếu có.
//! Tệp sinh ra mở đầu bằng `// Sinh bởi rust-saoc`: lần sau tệp không còn view tương ứng bị xoá, tệp viết tay (`*.native.swift`) không bao giờ bị đụng.
use super::swift::{compile_swiftui_css, routes_swift, view_struct_name};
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
}

pub fn build_swiftui(o: &Options) -> Result<Report, String> {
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
        match compile_swiftui_css(&parts, &name, &f.to_string_lossy(), loader, &css) {
            Ok(out) => {
                let file = format!("{name}.swift");
                std::fs::write(o.out.join(&file), out.code).map_err(io)?;
                report.warnings.extend(out.warnings.into_iter().map(|w| (rel_s.clone(), w)));
                report.written.push(file.clone());
                keep.push(file);
            }
            Err(e) => report.failed.push((rel_s, e.to_string())),
        }
    }
    if let Some((json, ctx)) = o.runtime {
        let code = routes_swift(json, ctx, "dist-runtime.json")?;
        std::fs::write(o.out.join("SaolaGenerated.swift"), code).map_err(io)?;
        report.written.push("SaolaGenerated.swift".into());
        keep.push("SaolaGenerated.swift".into());
    }
    // dọn tệp sinh ra từ view đã bị xoá/đổi tên (chỉ tệp có dấu của compiler)
    for e in std::fs::read_dir(o.out).map_err(io)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".swift") && !name.ends_with(".native.swift") && !keep.contains(&name) {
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
        let r = build_swiftui(&Options { views: &views, out: &out, css_files: &[css], runtime: Some((json, "web")) }).unwrap();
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
}
