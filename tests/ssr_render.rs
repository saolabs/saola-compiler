//! Cổng SSR Jinja: biên dịch `gates/fixtures/ssr/*.sao` rồi render bằng MiniJinja THẬT (cấu hình như laravel-rust: HTML autoescape,
//! SemiStrict) với `*.ctx.json`, so với `*.expected.html`. Đặt `BLESS=1` để ghi lại kỳ vọng (phải đọc diff trước khi commit).
use saola_compiler::source::SourceSplitter;
use saola_compiler::view::{compile_ssr, Whitespace};

fn template(src: &str) -> String {
    let parts = SourceSplitter::default().split(src).expect("tách được");
    compile_ssr(&parts, Whitespace::Php).unwrap_or_else(|e| panic!("SSR hỗ trợ fixture: {e}"))
}

/// Mọi fixture `.sao` được nạp làm template tên theo tên tệp (để `@include('tên')` chạy); chỉ fixture có `.ctx.json` được render và so kỳ vọng.
fn env_with(dir: &std::path::Path) -> minijinja::Environment<'static> {
    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(minijinja::UndefinedBehavior::SemiStrict);
    // hợp đồng `truthy` với saola-kit: truthiness của JS (xem emit_jinja::cond)
    env.add_function("truthy", |v: minijinja::Value| -> bool {
        use minijinja::value::ValueKind::*;
        match v.kind() {
            Undefined | None => false,
            Bool => v.is_true(),
            Number => v.as_i64().map(|n| n != 0).or_else(|| f64::try_from(v.clone()).ok().map(|f| f != 0.0 && !f.is_nan())).unwrap_or(true),
            String => v.as_str().is_some_and(|s| !s.is_empty()),
            _ => true,
        }
    });
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) == Some("sao") {
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            let tpl = template(&std::fs::read_to_string(&p).unwrap());
            env.add_template_owned(name.clone(), tpl.clone()).unwrap_or_else(|e| panic!("template {name} không hợp lệ: {e}\n{tpl}"));
        }
    }
    env
}

#[test]
fn fixtures_render_ra_html_mong_doi() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gates/fixtures/ssr");
    let env = env_with(&dir);
    let mut n = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("sao") {
            continue;
        }
        let Ok(ctx) = std::fs::read_to_string(p.with_extension("ctx.json")) else { continue };
        let v: serde_json::Value = serde_json::from_str(&ctx).unwrap();
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let got = env.get_template(&name).unwrap().render(minijinja::Value::from_serialize(&v)).unwrap_or_else(|e| panic!("render {name} lỗi: {e:#}\n{}", template(&std::fs::read_to_string(&p).unwrap())));
        let want_path = p.with_extension("expected.html");
        if std::env::var("BLESS").is_ok() {
            std::fs::write(&want_path, &got).unwrap();
        }
        let want = std::fs::read_to_string(&want_path).unwrap_or_default();
        assert_eq!(got, want, "{} lệch kỳ vọng", p.display());
        n += 1;
    }
    assert!(n > 0, "không có fixture SSR");
}
