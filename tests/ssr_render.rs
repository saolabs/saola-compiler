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
    // hợp đồng `saola-kit` (SPEC §17.14): `empty` = `App.Helper.empty` của client; `index_of` = `indexOf` (-1 khi vắng); `auth_user` = người dùng đăng nhập hoặc none
    env.add_function("empty", |v: minijinja::Value| -> bool {
        use minijinja::value::ValueKind::*;
        match v.kind() {
            Undefined | None => true,
            Bool => !v.is_true(),
            Number => v.as_i64().map(|n| n == 0).unwrap_or(false),
            String => matches!(v.as_str(), Some("") | Some("0")),
            Seq | Map => v.len() == Some(0),
            _ => false,
        }
    });
    env.add_function("index_of", |hay: minijinja::Value, x: minijinja::Value| -> i64 {
        if let Some(s) = hay.as_str() {
            return x.as_str().and_then(|n| s.find(n)).map(|i| i as i64).unwrap_or(-1);
        }
        hay.try_iter().ok().and_then(|it| it.into_iter().position(|e| e == x)).map(|i| i as i64).unwrap_or(-1)
    });
    env.add_function("auth_user", |state: &minijinja::State| -> minijinja::Value { state.lookup("__auth_user__").unwrap_or(minijinja::Value::from(())) });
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

/// Mọi tệp `.sao` THẬT mà emitter chịu phát phải cho ra template mà MiniJinja PHÂN TÍCH được (cú pháp hợp lệ). Không render (thiếu dữ liệu thật),
/// nhưng bắt được lỗi cú pháp Jinja sinh ra (ngoặc, thoát, tên khối trùng…) mà cổng id không thấy.
#[test]
fn tep_that_ra_template_jinja_hop_le() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() {
                if name != "node_modules" && name != "vendor" && name != ".git" && name != "target" {
                    walk(&p, out);
                }
            } else if name.ends_with(".sao") {
                out.push(p);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for r in ["vn360plus", "lamson.ai", "saola", "gehihi-app"] {
        walk(&root.join(r), &mut files);
    }
    let (mut ok, mut bad) = (0, Vec::new());
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        let Ok(parts) = SourceSplitter::default().split(&src) else { continue };
        let Ok(tpl) = compile_ssr(&parts, Whitespace::Php) else { continue };
        let mut env = minijinja::Environment::new();
        match env.add_template_owned("t".to_string(), tpl.clone()) {
            Ok(_) => ok += 1,
            Err(e) => bad.push(format!("{}: {e}", f.display())),
        }
    }
    assert!(bad.is_empty(), "{} template sai cú pháp Jinja:\n{}", bad.len(), bad.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
    println!("{ok} tệp thật cho template Jinja hợp lệ");
}

/// Hàm định nghĩa trong `<script setup>` chỉ tồn tại ở client: dùng nó trong template phải bị TỪ CHỐI khi SSR (không phát lời gọi hàm không có).
#[test]
fn ham_cua_script_bi_tu_choi_khi_ssr() {
    let src = "<script setup>\n    function shout(x) { return x + '!'; }\n</script>\n<template>\n<p>{{ shout('a') }}</p>\n</template>\n";
    let parts = SourceSplitter::default().split(src).unwrap();
    let err = compile_ssr(&parts, Whitespace::Php).expect_err("phải từ chối");
    assert!(err.to_string().contains("shout"), "{err}");
    // helper chưa đăng ký cũng bị từ chối; helper trong danh sách thì qua (tập hàm của script đặt lại theo từng view)
    let unknown = "<template>\n<p>{{ shout('a') }}</p>\n</template>\n";
    let parts = SourceSplitter::default().split(unknown).unwrap();
    assert!(compile_ssr(&parts, Whitespace::Php).expect_err("helper lạ").to_string().contains("danh sách helper SSR"));
    let ok = "<template>\n<p>{{ trans('a') }}</p>\n</template>\n";
    let parts = SourceSplitter::default().split(ok).unwrap();
    assert!(compile_ssr(&parts, Whitespace::Php).is_ok());
}

/// `auth().user()` / `auth().check()` phía server = helper `auth_user()`: khi có người dùng đăng nhập, nhánh đã-đăng-nhập phải hiện (fixture `helpers`
/// chỉ chạy nhánh khách trong cổng hydrate, vì client trong jsdom không có phiên).
#[test]
fn auth_user_dang_nhap_thi_hien_nhanh_nguoi_dung() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gates/fixtures/ssr");
    let env = env_with(&dir);
    let ctx = serde_json::json!({"__VIEW_ID__": "vz", "__auth_user__": {"name": "Ann"}});
    let html = env.get_template("helpers").unwrap().render(minijinja::Value::from_serialize(&ctx)).unwrap();
    assert!(html.contains("<u class=\"vz-r1k11\">in</u>"), "{html}");
    assert!(html.contains("-s-->Ann<!--"), "{html}");
    assert!(!html.contains("guest"), "{html}");
}

/// `@section('meta:title', 'Trang ' + name)` là block `section__meta_title` mà vỏ trang (saola-kit) render riêng: `+` với chuỗi phải thành `~`
/// (MiniJinja không cộng số với chuỗi), kể cả khi `name` là số.
#[test]
fn section_meta_render_duoc_voi_chuoi_cong_so() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gates/fixtures/ssr");
    let env = env_with(&dir);
    let tpl = env.get_template("page").unwrap();
    for (name, want) in [(serde_json::json!("x"), "Trang x"), (serde_json::json!(7), "Trang 7")] {
        let ctx = minijinja::Value::from_serialize(serde_json::json!({ "name": name, "__layout__": "", "__VIEW_ID__": "v1" }));
        let mut state = tpl.eval_to_state(ctx).unwrap();
        assert_eq!(state.render_block("section__meta_title").unwrap(), want);
    }
}

/// `@pageStart/@pageEnd` của layout = thân nằm trong tài liệu của hệ thống: Jinja kế thừa view hệ thống (`__system__ ~ 'app'`), thân đi vào
/// `{% block page %}`; block `@section('meta:…')` của trang ghi đè block cùng tên của view hệ thống — cả chuỗi trang → layout → hệ thống.
#[test]
fn page_start_end_ke_thua_view_he_thong_va_section_ghi_de_block_meta() {
    let base = "<template>\n@pageStart\n<div class=\"root\">\n@useBlock('shell')\n</div>\n@pageEnd\n</template>\n";
    let mid = "<template>\n@extends(__layout__ + 'base')\n@block('shell')\n<main>@useBlock('content')</main>\n@endblock\n</template>\n<link rel=\"stylesheet\" href=\"/a.css?v=1&w=2\">\n";
    let page = "<script setup>\n    @props({ name: 'x' })\n</script>\n<template>\n@extends(__layout__ + 'mid')\n@section('meta:title', 'Trang ' + name)\n@block('content')\n<h1>{{ name }}</h1>\n@endblock\n</template>\n<link rel=\"stylesheet\" href=\"/b.css\">\n";
    let mut env = minijinja::Environment::new();
    env.set_undefined_behavior(minijinja::UndefinedBehavior::SemiStrict);
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    // view hệ thống (viết tay, Jinja): có block `page` và block meta mặc định
    env.add_template("sysapp", "<html><head><title>{% block section__meta_title %}mặc định{% endblock %}</title>{% block head_assets %}{% endblock %}</head><body><div id=\"app-root\">{% block page %}{% endblock %}</div></body></html>").unwrap();
    for (name, src) in [("base", base), ("mid", mid), ("page", page)] {
        env.add_template_owned(name, template(src)).unwrap_or_else(|e| panic!("template {name}: {e:#}"));
    }
    let ctx = |name: &str| minijinja::Value::from_serialize(serde_json::json!({ "__system__": "sys", "__layout__": "", "__VIEW_ID__": "v1", "name": name }));
    let out = env.get_template("page").unwrap().render(ctx("Lan")).unwrap();
    assert!(out.starts_with("<html><head><title>Trang Lan</title>") && out.contains("</head><body><div id=\"app-root\"><!--s:v:v1-"), "{out}");
    assert!(out.contains("<h1") && out.contains("Lan") && out.contains("<main "), "{out}");
    // `<link rel=stylesheet>` của layout rồi của trang cộng dồn vào block `head_assets` của view hệ thống (cha → con), `&` được thoát
    assert!(out.contains("</title><link rel=\"stylesheet\" href=\"/a.css?v=1&amp;w=2\"><link rel=\"stylesheet\" href=\"/b.css\"></head>"), "{out}");
    // trang không khai section thì giữ tiêu đề mặc định của view hệ thống
    let plain = "<template>\n@extends(__layout__ + 'mid')\n@block('content')\n<p>a</p>\n@endblock\n</template>\n";
    env.add_template_owned("plain", template(plain)).unwrap();
    assert!(env.get_template("plain").unwrap().render(ctx("x")).unwrap().contains("<title>mặc định</title>"));
}

/// `<style>` của layout và của trang nằm sẵn trong `<head>` (đợi JS chèn thì trang nháy bản chưa có kiểu), sau link của cùng view. Client nhận lại thẻ
/// theo `data-sao-style`, nội dung và thuộc tính, nên CSS trong HTML phải trùng từng ký tự với `styles[]` của bản JS.
#[test]
fn style_cua_view_nam_trong_head_va_trung_ban_js() {
    let layout = "<template>\n@pageStart\n<main>@useBlock('content')</main>\n@pageEnd\n</template>\n<style>\nmain > p::before { content: \"\\201C&\"; }\n</style>\n<link rel=\"stylesheet\" href=\"/a.css\">\n";
    let page = "<template>\n@extends(__layout__ + 'lay')\n@block('content')\n<p class=\"x\">a</p>\n@endblock\n</template>\n<style scoped media=\"screen\">@media print{#id{color:red}}.x{color:blue}</style>\n";
    let mut env = minijinja::Environment::new();
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    env.add_template("sysapp", "<head>{% block head_assets %}{% endblock %}</head><body>{% block page %}{% endblock %}</body>").unwrap();
    env.add_template_owned("lay", template(layout)).unwrap();
    env.add_template_owned("page", template(page)).unwrap();
    let out = env.get_template("page").unwrap().render(serde_json::json!({ "__system__": "sys", "__layout__": "", "__VIEW_ID__": "v1" })).unwrap();
    let head = &out[..out.find("</head>").unwrap()];
    assert!(head.starts_with("<head><link rel=\"stylesheet\" href=\"/a.css\"><style data-sao-style>main > p::before { content: \"\\201C&\"; }</style><style data-sao-style media=\"screen\">"), "{head}");
    assert_eq!(out.matches("<style").count(), 2, "{out}");

    let css = &head[head.rfind("\">").unwrap() + 2..head.rfind("</style>").unwrap()];
    let scope = out.split_once("-scontent-1 ").unwrap().1.split(' ').next().unwrap();
    assert_eq!(css, format!("@media print{{#id.{scope} {{color:red}}}}.x.{scope} {{color:blue}}"), "{out}");
    let parts = SourceSplitter::default().split(page).expect("tách được");
    let js = format!("{:?}", saola_compiler::view::parse_scripts(&parts.cleaned_content).unwrap().styles);
    assert!(js.contains(&format!("{css:?}")), "{css}\n{js}");

    // view hệ thống cũ chưa có block `head_assets`: trang vẫn render, chỉ là không có style trong head
    env.add_template("sysapp", "<body>{% block page %}{% endblock %}</body>").unwrap();
    env.add_template_owned("lay", template(layout)).unwrap();
    env.add_template_owned("page", template(page)).unwrap();
    let old = env.get_template("page").unwrap().render(serde_json::json!({ "__system__": "sys", "__layout__": "", "__VIEW_ID__": "v1" })).unwrap();
    assert!(old.contains("<main") && !old.contains("<style"), "{old}");
}

/// `href(tên, params)` là luật URL của view (docs/URL_AND_ROUTE_RULES.md): saola-kit đăng ký hàm Jinja `href`, nên SSR phải nhận và phát nguyên lời gọi.
#[test]
fn href_qua_duoc_ssr() {
    let tpl = template("<template>\n<a href=\"{{ href('app.agents.show', { slug: a.slug }) }}\">x</a>\n</template>\n");
    assert!(tpl.contains("href(\"app.agents.show\"") || tpl.contains("href('app.agents.show'"), "{tpl}");
}

/// Trang độc lập (`@pageStart … @pageEnd`, không `@extends`) được khai `@section('meta:…')`: SSR đặt block meta NGOÀI `{% block page %}` để
/// view hệ thống in vào `<head>` (tiêu đề không lọt vào thân), còn JS đăng ký section để runtime đổi `document.title` khi điều hướng SPA —
/// ở `prerender()` nếu trang `@await` (runtime gắn section ngay sau prerender, trước khi dữ liệu về), ở `render()` nếu không.
#[test]
fn trang_doc_lap_khai_duoc_section_meta() {
    let page = "<template>\n@section('meta:title', 'Việc cần làm')\n@pageStart\n<main>a</main>\n@pageEnd\n</template>\n";
    let mut env = minijinja::Environment::new();
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::Html);
    env.add_template("sysapp", "<title>{% block section__meta_title %}mặc định{% endblock %}</title><body>{% block page %}{% endblock %}</body>").unwrap();
    env.add_template_owned("page", template(page)).unwrap();
    let out = env.get_template("page").unwrap().render(serde_json::json!({ "__system__": "sys", "__VIEW_ID__": "v1" })).unwrap();
    assert!(out.starts_with("<title>Việc cần làm</title><body><!--s:v:v1-s-->"), "{out}");
    assert_eq!(out.matches("Việc cần làm").count(), 1, "{out}");

    let js = |src: &str| {
        let parts = SourceSplitter::default().split(src).expect("tách được");
        saola_compiler::view::compile_render(&parts, "").unwrap_or_else(|e| panic!("{e}"))
    };
    let section = "this.section('meta:title', { type: 'static', contentType: 'text', stateKeys: [] }, () => 'Việc cần làm');";
    let render = js(page);
    assert!(render.contains(section) && render.find(section) < render.find("return this.wrapper("), "{render}");
    // trang `@await`: section tĩnh nằm ở `prerender()` (cấu hình đánh dấu), không lặp lại ở `render()`
    // trang `@await` có dữ liệu: section tĩnh chuyển sang `prerender()`, không còn trong `render()`
    let awaited = js(&format!("<script setup>\n    @vars(items: any[] = [])\n</script>\n{}", page.replace("<template>\n", "<template>\n@await\n").replace("<main>a</main>", "<main>{{ items.length }}</main>")));
    assert!(!awaited.contains(section), "{awaited}");
}

/// Ngoài `meta:*`, `@section/@block` ở view độc lập vẫn bị từ chối; `meta:*` phụ thuộc biến ở view `@await` không `@extends` cũng vậy
/// (runtime chỉ gắn section trước khi dữ liệu về — tiêu đề sẽ không đổi), lỗi chỉ ra cách sửa.
#[test]
fn section_khong_phai_meta_o_view_doc_lap_van_bi_tu_choi() {
    let compile = |src: &str| {
        let parts = SourceSplitter::default().split(src).expect("tách được");
        saola_compiler::view::compile_render(&parts, "").map(|_| ())
    };
    assert!(compile("<template>\n@section('sidebar', 'a')\n<p>a</p>\n</template>\n").is_err());
    let dynamic = "<script setup>\n    @vars(name: string = '')\n</script>\n<template>\n@await\n@section('meta:title', name)\n@pageStart\n<p>{{ name }}</p>\n@pageEnd\n</template>\n";
    let err = compile(dynamic).unwrap_err().to_string();
    assert!(err.contains("meta:title") && err.contains("@extends"), "{err}");
}
