//! Hợp đồng `rust-saoc compile <tệp|-> --json` mà `@saolabs/builder` gọi (cùng khoá với `saoc` PHP).
use std::io::Write;
use std::process::{Command, Stdio};

const SAO: &str = "<script setup lang=\"ts\">\n@state(n: number = 1)\n</script>\n<template>\n<p>{{ n }}</p>\n</template>\n";

fn run(args: &[&str]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-saoc"))
        .arg("compile").arg("-").args(args)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().unwrap();
    child.stdin.take().unwrap().write_all(SAO.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap())
}

#[test]
fn json_has_builder_keys_and_view_path() {
    let (code, out) = run(&["--json", "--view-path=web.demo", "--fn=View", "--factory=ViewFactory", "--namespace=web.", "--lang=js", "--id-mode=terse"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    for k in ["js", "blade", "css", "imports", "markers", "warnings", "lang"] {
        assert!(v.get(k).is_some(), "thiếu khoá {k}");
    }
    assert!(v["js"].as_str().unwrap().contains("__VIEW_PATH__ = 'web.demo'"));
    assert!(!v["blade"].as_str().unwrap().is_empty());
}

#[test]
fn emit_js_only_and_blade_only() {
    let (_, js) = run(&["--json", "--emit=js"]);
    let js: serde_json::Value = serde_json::from_str(&js).unwrap();
    assert!(js["blade"].as_str().unwrap().is_empty() && !js["js"].as_str().unwrap().is_empty());
    let (_, bl) = run(&["--json", "--emit=blade"]);
    let bl: serde_json::Value = serde_json::from_str(&bl).unwrap();
    assert!(bl["js"].as_str().unwrap().is_empty() && !bl["blade"].as_str().unwrap().is_empty());
}

#[test]
fn unsupported_flags_exit_2() {
    assert_eq!(run(&["--json", "--directives=x"]).0, 2);
    assert_eq!(run(&["--json", "--sandbox"]).0, 2);
    assert_eq!(run(&["--json", "--nope"]).0, 2);
}

#[test]
fn literal_internal_path_warns_by_default_and_fails_when_strict() {
    let run_src = |flags: &[&str], src: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rust-saoc"))
            .args(["compile", "-", "--json"]).args(flags)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().unwrap();
        child.stdin.take().unwrap().write_all(src.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    };
    let bad = "<template>\n<a href=\"/todos\">x</a>\n</template>\n";
    let (code, out, _) = run_src(&[], bad);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["warnings"][0].as_str().unwrap().contains("dòng 2"));
    let (code, _, err) = run_src(&["--strict-urls"], bad);
    assert_eq!(code, 3);
    assert!(err.contains("dòng 2") && err.contains("href("), "{err}");
    let ok = "<template>\n<a href=\"/todos\">x</a> sao-allow-url: ví dụ\n</template>\n";
    assert_eq!(run_src(&["--strict-urls"], ok).0, 0);
}

fn compile_src(src: &str) -> serde_json::Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-saoc"))
        .args(["compile", "-", "--json"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().unwrap();
    child.stdin.take().unwrap().write_all(src.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn use_and_import_from_outside_script() {
    let v = compile_src("@import(type { Row } from './types')\n@import({ money } from '@web/lib/format')\n@use(__module__ + 'roster.item' as RosterItem)\n@props(rows: Row[] = [])\n<RosterItem :row=\"rows\" />\n<p @click(App.Http.post(money(1)))>x</p>\n");
    let js = v["js"].as_str().unwrap();
    assert!(js.contains("import type { Row } from './types';"), "{js}");
    assert!(js.contains("import { money } from '@web/lib/format';"), "{js}");
    assert_eq!(v["lang"], "ts");
    assert!(!v["blade"].as_str().unwrap().contains("@import"), "{}", v["blade"]);
}

#[test]
fn bare_declarations_without_parens() {
    let v = compile_src("@state title: string = 'Việc'\n@props {\n    name: string = 'abc',\n    id: number = 0\n}\n@vars { rows: any[] = [] }\n@use __base__ + 'x.card' as Card\n@import { money } from '@web/lib/format'\n@const [a, b] = useState(0), c = 1;\n<Card :n=\"a\" /><p>{{ title }} {{ name }} {{ c }}</p>\n");
    let js = v["js"].as_str().unwrap();
    assert_eq!(v["lang"], "ts");
    assert!(js.contains("import { money } from '@web/lib/format';"), "{js}");
    assert!(js.contains("name?: string;") && js.contains("rows?: any[];"), "{js}");
    assert!(!v["blade"].as_str().unwrap().contains("@state"), "{}", v["blade"]);
}

#[test]
fn extends_without_parens_in_template() {
    let v = compile_src("@state n: number = 0\n<template>\n    @extends __layout__ + 'app'\n    @block('content')<p>{{ n }}</p>@endblock\n</template>\n");
    assert!(v["js"].as_str().unwrap().contains("hasSuperView: true"), "{}", v["js"]);
}

/// Biên dịch cho một nền tảng; trả (mã thoát, JSON hoặc lỗi).
fn compile_on(name: &str, src: &str, platform: &str) -> (i32, serde_json::Value, String) {
    let path = std::env::temp_dir().join(format!("sao_platform_{}_{name}.sao", std::process::id()));
    std::fs::write(&path, src).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rust-saoc")).args(["compile", path.to_str().unwrap(), "--json", platform]).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    (out.status.code().unwrap(), serde_json::from_slice(&out.stdout).unwrap_or_default(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn platform_parts_reach_only_their_own_build() {
    let src = "@state n: number = 0\n<script setup lang=\"ts\">\nfunction go1(): void { setN(1); }\n</script>\n<script macos setup lang=\"ts\">\nfunction key(): string { return 'Cmd'; }\n</script>\n<script setup=\"web, windows\" lang=\"ts\">\nfunction key(): string { return 'Ctrl'; }\n</script>\n<script web setup lang=\"ts\">\nfunction title(): void { document.title = 'x'; }\n</script>\n<template>\n<p>{{ n }}@only('web')<b>trang</b>@endonly<macos><i>app</i></macos></p>\n</template>";
    let (code, web, _) = compile_on("web", src, "--platform=web");
    assert_eq!(code, 0);
    let (js, html) = (web["js"].as_str().unwrap(), web["blade"].as_str().unwrap());
    // mọi `<script setup>` của nền tảng này đều vào view, không chỉ khối đầu
    assert!(js.contains("function go1") && js.contains("'Ctrl'") && js.contains("function title") && !js.contains("'Cmd'"), "{js}");
    assert!(html.contains(">trang</b>") && !html.contains(">app</i>"), "{html}");
    assert!(!js.contains("windows") && !js.contains("macos") && !html.contains("only"), "không để lại dấu nền tảng: {js}\n{html}");
    assert_eq!(web["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().unwrap().contains("document")).count(), 0, "script dành cho web được dùng DOM");
    // không ghi cờ = web
    assert_eq!(compile_src(src)["js"].as_str().unwrap(), js);

    let mac = compile_on("mac", src, "--platform=macOS").1;
    let js = mac["js"].as_str().unwrap();
    assert!(js.contains("'Cmd'") && !js.contains("'Ctrl'") && js.contains("app") && !js.contains("trang"), "{js}");
    // một bản chạy chung cho hai nền tảng thì view phải giống nhau ở cả hai
    assert_eq!(compile_on("mobile", src, "--platform=ios,android").0, 0);
    let (code, _, error) = compile_on("desktop", src, "--platform=macos,windows");
    assert!(code == 3 && error.contains("khác nhau giữa macos, windows"), "{error}");
    let (code, _, error) = compile_on("unknown", src, "--platform=iphone");
    assert!(code == 2 && error.contains("không có nền tảng `iphone`"), "{error}");
}

#[test]
fn lint_reads_every_platform_and_reports_once() {
    let dir = std::env::temp_dir().join(format!("sao_platform_lint_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lint = |src: &str| {
        let file = dir.join("a.sao");
        std::fs::write(&file, src).unwrap();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_rust-saoc")).arg("lint").arg(&file).output().unwrap();
        (out.status.code().unwrap(), String::from_utf8(out.stderr).unwrap().replace(file.to_str().unwrap(), "a.sao"))
    };
    // DOM: script web thì được, script chung và script iOS thì nhắc, mỗi chỗ một lần
    let (code, found) = lint("<script web setup>\nfunction a() { document.title = ''; }\n</script>\n<script setup>\nfunction b() { document.title = ''; }\n</script>\n<script ios setup>\nfunction c() { window.x = 1; }\n</script>\n<template><p/></template>");
    assert_eq!((code, found.matches("cảnh báo").count()), (0, 2), "{found}");
    assert!(found.contains("a.sao:5:") && found.contains("a.sao:8:") && !found.contains("a.sao:2:"), "{found}");
    let (code, found) = lint("<script setup>\n</script>\n<script android setup>\nfunction a() { const = 1; }\n</script>\n<template><p/></template>");
    assert!(code == 3 && found.contains("a.sao:4:") && found.contains("lỗi cú pháp"), "{found}");
    let (code, found) = lint("<template>\n<ios><p/>\n</template>");
    assert!(code == 3 && found.contains("a.sao:2:1: lỗi: `<ios>` chưa đóng"), "{found}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_component_cannot_be_named_after_a_platform() {
    let (code, _, error) = compile_on("name", "@use __component__ + 'win' as Windows\n<template>\n<p>a</p>\n</template>", "--platform=web");
    assert!(code == 3 && error.contains("`Windows` là thẻ nền tảng"), "{error}");
}
