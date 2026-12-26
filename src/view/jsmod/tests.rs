//! Test của bộ dịch module TS: kiểm đầu ra Swift và các chẩn đoán (so với Node nằm ở `gates/jsmod.sh`).
use super::*;

fn tr(src: &str) -> ModuleOut {
    translate(src, "t.ts", "JSM_t", &|s| match s {
        "@saolabs/client" => Import::Client,
        "./other" => Import::Module { ident: "JSM_other".into(), exports: vec!["a".into(), "b".into()] },
        "left-pad" => Import::Missing("gói `left-pad` chưa có bản native".into()),
        _ => Import::Ignore,
    })
    .expect("dịch được")
}

#[test]
fn function_and_class_become_runtime_calls() {
    let m = tr("export function add(a: number, b = 2) { return a + b; }\nexport class K { #n = 1; get n() { return this.#n; } }");
    assert!(m.code.contains("g_add = JS2.fn(\"add\")"), "{}", m.code);
    assert!(m.code.contains("JS2.add(v_a, v_b)"));
    assert!(m.code.contains("if v_b.isUndefined { v_b = .num(2) }"));
    assert!(m.code.contains("JS2.makeClass(\"K\", parent: nil)"));
    assert!(m.code.contains("kind: .get"));
    assert!(m.code.contains("\"#n\""));
    assert_eq!(m.exports, vec!["add", "K"]);
}

#[test]
fn async_functions_are_marked_for_the_view() {
    let m = tr("export async function load() { await 1; }\nexport const ping = async () => 1;\nexport function sync() { return 1; }");
    assert!(m.code.contains("JS2.async {"));
    assert_eq!(m.async_exports.into_iter().collect::<Vec<_>>(), vec!["load", "ping"]);
}

#[test]
fn dom_use_is_a_warning_with_line_and_the_module_still_translates() {
    let m = tr("export function boot() {\n  const el = document.getElementById('x');\n  return el;\n}");
    assert!(m.warnings.iter().any(|w| w.contains("t.ts:2") && w.contains("DOM `document`")), "{:?}", m.warnings);
    assert!(m.unsupported.is_empty());
    assert!(m.code.contains("JS2.global(\"document\")"));
}

#[test]
fn typeof_window_is_decided_at_compile_time() {
    let m = tr("export const web = typeof window !== 'undefined';");
    assert!(m.code.contains(".str(\"undefined\")"), "{}", m.code);
}

#[test]
fn unsupported_constructs_name_the_binding_and_line_without_failing_the_module() {
    let m = tr("export function ok() { return 1; }\nexport function* gen() { yield 1; }\nexport const big = 10n;");
    assert!(m.unsupported["gen"].contains("t.ts:2") && m.unsupported["gen"].contains("generator"), "{:?}", m.unsupported);
    assert!(m.unsupported["big"].contains("BigInt"));
    assert!(!m.unsupported.contains_key("ok"));
    assert!(m.code.contains("JS2.unsupported"));
}

#[test]
fn missing_npm_import_fails_only_where_used_at_runtime() {
    let m = tr("import pad from 'left-pad';\nexport function f(s: string) { return pad(s, 5); }\nexport function g() { return 1; }");
    assert!(m.unsupported.keys().any(|k| k.starts_with("import:")), "{:?}", m.unsupported);
    assert!(m.code.contains("JS2.missingImport(\"left-pad\")"), "{}", m.code);
}

#[test]
fn reexport_of_an_import_points_at_its_source() {
    let m = tr("import { a } from './other';\nexport { a };");
    // module khác đọc `JSM_t.g_a`, không qua `namespace`
    assert!(m.code.contains("static var g_a: JSVal { JSM_other.g_a }"), "{}", m.code);
    assert!(m.code.contains("(\"a\", g_a)"));
    assert!(m.code.contains("try JSM_other.load()"));
    let k = translate_kotlin("import { a } from './other';\nexport { a };", "t.ts", "JSM_t", &|_| Import::Module { ident: "JSM_other".into(), exports: vec!["a".into()] }, "app.x").unwrap();
    assert!(k.code.contains("val g_a: JSVal get() = JSM_other.g_a"), "{}", k.code);
}

#[test]
fn renamed_exports_have_a_name_of_their_own() {
    let m = tr("import { App } from '@saolabs/client';\nlet n = 1;\nexport { n as count, App };");
    assert!(m.code.contains("static var g_count: JSVal { g_n }"), "{}", m.code);
    assert!(m.code.contains("static var g_App: JSVal { (try? JS2.global(\"App\")) ?? .undefined }"), "{}", m.code);
    // tên export trùng một khai báo khác: phải báo, không trỏ nhầm
    let clash = tr("const a = 1;\nconst b = 2;\nexport { a as b };");
    assert!(clash.unsupported.contains_key("b"), "{:?}", clash.unsupported);
}

#[test]
fn return_inside_finally_is_refused_but_await_in_try_is_fine() {
    let r = translate("export async function f() { try { await 1; } finally { return 2; } }", "t.ts", "JSM_t", &|_| Import::Ignore).unwrap();
    assert!(r.unsupported["f"].contains("finally"), "{:?}", r.unsupported);
}

#[test]
fn switch_loops_and_labels_lower_to_labeled_swift() {
    let m = tr("export function f(x: number) { outer: for (let i = 0; i < 3; i++) { for (const y of [1]) { if (y) continue outer; } } switch (x) { case 1: return 'a'; default: return 'b'; } }");
    assert!(m.code.contains("L_outer: while true"), "{}", m.code);
    assert!(m.code.contains("continue L_outer"));
    assert!(m.code.contains("JS2.strictEq"));
}

#[test]
fn kotlin_target_uses_anonymous_functions_and_labeled_returns() {
    let m = translate_kotlin("export async function f(n = 1) { for (;;) { if (n) break; } return await n; }", "t.ts", "JSM_t", &|_| Import::Ignore, "app.x").expect("dịch được");
    assert!(m.code.contains("package app.x"), "{}", m.code);
    assert!(m.code.contains("object JSM_t {"));
    assert!(m.code.contains("JS2.fn(\"f\", fun(self_: JSVal, __a1: List<JSVal>): JSVal {"), "{}", m.code);
    assert!(m.code.contains("return JS2.async async@{"));
    assert!(m.code.contains("return@async JS2.await(v_n)"));
    assert!(m.code.contains("@ while (true) {"));
    assert!(m.code.contains("if (v_n.isUndefined) { v_n = JSVal.num(1) }"), "{}", m.code);
    assert!(!m.code.contains("throws") && !m.code.contains(" nil"));
}
