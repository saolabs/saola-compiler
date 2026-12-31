//! Luật script dùng chung mọi nền tảng (docs/SAOLA_SCRIPT_SPEC.md): lỗi cú pháp và API chỉ có trên web, chỉ đúng `dòng:cột`
//! của tệp nguồn. Mã riêng cho web đặt trong `<script web setup>` hoặc `*.web.ts`; dòng có `sao-allow-web` được miễn (kèm lý do).
use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFinding {
    pub line: usize,
    pub column: usize,
    /// Lỗi cú pháp: tệp không biên dịch được. Còn lại là API web (cảnh báo, `--strict-portable` thì lỗi).
    pub syntax: bool,
    pub message: String,
}

const STORAGE: &str = "dùng App.Storage";
const HTTP: &str = "dùng App.Http";
const ROUTER: &str = "dùng App.Router và href()";
const DOM: &str = "mã dùng chung không đụng DOM: dùng state/@bind trong view hoặc dịch vụ App.*, phần riêng cho web đặt trong `<script web setup>` hoặc *.web.ts";

/// Biến toàn cục chỉ có trên trình duyệt. Tên được khai báo trong cùng tệp thì không tính.
const GLOBALS: &[(&str, &str)] = &[
    ("document", DOM),
    ("window", DOM),
    ("navigator", "dùng App.Native"),
    ("localStorage", STORAGE),
    ("sessionStorage", STORAGE),
    ("fetch", HTTP),
    ("XMLHttpRequest", HTTP),
    ("location", ROUTER),
    ("history", ROUTER),
    ("MutationObserver", DOM),
    ("ResizeObserver", DOM),
    ("IntersectionObserver", DOM),
    ("requestAnimationFrame", DOM),
    ("getComputedStyle", DOM),
    ("matchMedia", DOM),
    ("FileReader", DOM),
    ("DOMParser", DOM),
];

/// Thành viên DOM, báo trên mọi đối tượng (`x.querySelector`).
/// Kiểu không có trong chuẩn kiểu dữ liệu của SaolaScript (docs/SAOLA_SCRIPT_SPEC.md): native không có kiểu tương ứng.
const TYPES: &[(&str, &str)] = &[
    ("Date", "giữ chuỗi ISO, định dạng bằng App.Helper"),
    ("Map", "dùng object `Record<string, T>`"),
    ("WeakMap", "dùng object `Record<string, T>`"),
    ("Set", "dùng mảng `T[]`"),
    ("WeakSet", "dùng mảng `T[]`"),
    ("RegExp", "dùng phương thức chuỗi hoặc App.Helper"),
    ("Function", "khai rõ dạng `(x: T) => R`"),
    ("bigint", "dùng number hoặc string"),
    ("symbol", "dùng string"),
];

const MEMBERS: &[&str] = &[
    "querySelector",
    "querySelectorAll",
    "getElementById",
    "getElementsByClassName",
    "getElementsByTagName",
    "addEventListener",
    "removeEventListener",
    "innerHTML",
    "outerHTML",
    "insertAdjacentHTML",
    "appendChild",
    "createElement",
    "classList",
    "scrollIntoView",
    "getBoundingClientRect",
];

/// `(dòng, cột)` 1-based của byte `at`; cột đếm theo ký tự.
pub fn position(src: &str, at: usize) -> (usize, usize) {
    let before = &src[..at.min(src.len())];
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[start..].chars().count() + 1)
}

struct Declared(HashSet<String>);
impl<'a> Visit<'a> for Declared {
    fn visit_binding_identifier(&mut self, it: &js::BindingIdentifier<'a>) {
        self.0.insert(it.name.to_string());
    }
}

struct Walker<'s> {
    declared: &'s HashSet<String>,
    found: Vec<(usize, String)>,
}

impl Walker<'_> {
    fn portable_type(&mut self, name: &str, at: u32) {
        if let Some((_, hint)) = TYPES.iter().find(|(t, _)| *t == name)
            && !self.declared.contains(name)
        {
            self.found.push((at as usize, format!("kiểu `{name}` không dùng được trên mọi nền tảng: {hint}")));
        }
    }
}

impl<'a> Visit<'a> for Walker<'_> {
    fn visit_ts_type_reference(&mut self, it: &js::TSTypeReference<'a>) {
        if let js::TSTypeName::IdentifierReference(id) = &it.type_name {
            self.portable_type(id.name.as_str(), it.span.start);
        }
        walk::walk_ts_type_reference(self, it);
    }

    fn visit_ts_big_int_keyword(&mut self, it: &js::TSBigIntKeyword) {
        self.portable_type("bigint", it.span.start);
    }

    fn visit_ts_symbol_keyword(&mut self, it: &js::TSSymbolKeyword) {
        self.portable_type("symbol", it.span.start);
    }


    fn visit_identifier_reference(&mut self, it: &js::IdentifierReference<'a>) {
        let name = it.name.as_str();
        if let Some((_, hint)) = GLOBALS.iter().find(|(g, _)| *g == name)
            && !self.declared.contains(name)
        {
            self.found.push((it.span.start as usize, format!("`{name}` chỉ có trên web: {hint}")));
        }
    }

    fn visit_static_member_expression(&mut self, it: &js::StaticMemberExpression<'a>) {
        let name = it.property.name.as_str();
        if MEMBERS.contains(&name) {
            self.found.push((it.property.span.start as usize, format!("`.{name}` là DOM: {DOM}")));
        }
        walk::walk_static_member_expression(self, it);
    }
}

/// Khai báo của Sao viết trong script (`@vars(…)`, `@props {…}`) không phải TypeScript: thay bằng khoảng trắng, giữ nguyên
/// vị trí mọi ký tự còn lại. `@const x = …` / `@let x = …` giữ phần biểu thức để vẫn được kiểm.
fn without_declarations(code: &str) -> String {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| Regex::new(r"(?m)^[ \t]*(@)([A-Za-z]+)").unwrap());
    let mut out = code.as_bytes().to_vec();
    let mut done = 0;
    for found in head.captures_iter(code) {
        let (at, name) = (found.get(1).expect("nhóm 1").start(), found.get(2).expect("nhóm 2"));
        if at < done {
            continue;
        }
        let rest = code[name.end()..].trim_start_matches([' ', '\t']);
        if matches!(name.as_str(), "const" | "let") && rest.len() < code.len() - name.end() && !rest.starts_with('(') {
            out[at] = b' ';
            continue;
        }
        // hết khai báo: cuối dòng đầu tiên mà mọi ngoặc đã đóng
        let (mut depth, mut quote, mut escaped) = (0i32, None, false);
        let mut end = code.len();
        for (i, c) in code.bytes().enumerate().skip(name.end()) {
            match quote {
                Some(q) => {
                    if !escaped && c == q {
                        quote = None;
                    }
                    escaped = !escaped && c == b'\\';
                }
                None => match c {
                    b'\'' | b'"' | b'`' => quote = Some(c),
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth -= 1,
                    b'\n' if depth <= 0 => {
                        end = i;
                        break;
                    }
                    _ => {}
                },
            }
        }
        for byte in &mut out[at..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        done = end;
    }
    // chỉ thay nguyên ký tự (cả cụm UTF-8 nằm trong vùng bị xóa) nên vẫn là UTF-8
    String::from_utf8(out).expect("UTF-8")
}

/// Một đoạn TypeScript bắt đầu ở byte `offset` của `src`.
fn lint_code(src: &str, offset: usize, code: &str, out: &mut Vec<ScriptFinding>) {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, code, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.first() {
        let at = e.labels.first().map_or(0, |l| l.offset() as usize);
        let (line, column) = position(src, offset + at);
        out.push(ScriptFinding { line, column, syntax: true, message: format!("lỗi cú pháp: {}", e.message) });
        return;
    }
    let mut declared = Declared(HashSet::new());
    declared.visit_program(&ret.program);
    let mut walker = Walker { declared: &declared.0, found: Vec::new() };
    walker.visit_program(&ret.program);
    let lines: Vec<&str> = src.lines().collect();
    for (at, message) in walker.found {
        let (line, column) = position(src, offset + at);
        if !lines.get(line - 1).is_some_and(|l| l.contains("sao-allow-web")) {
            out.push(ScriptFinding { line, column, syntax: false, message });
        }
    }
}

/// Lint một tệp nguồn: `.sao` (các khối `<script setup>`) hoặc `.ts`. `*.web.ts` được miễn toàn bộ.
pub fn lint(path: &str, src: &str) -> Vec<ScriptFinding> {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    if path.ends_with(".web.ts") || path.ends_with(".d.ts") {
        return out;
    }
    if path.ends_with(".ts") {
        lint_code(src, 0, src, &mut out);
        return out;
    }
    let re = SCRIPT.get_or_init(|| Regex::new(r"(?ms)^[ \t]*<script\b[^>]*\bsetup\b[^>]*>(.*?)</script>").unwrap());
    for found in re.captures_iter(src) {
        let body = found.get(1).expect("nhóm 1");
        lint_code(src, body.start(), &without_declarations(body.as_str()), &mut out);
    }
    out.sort_by_key(|f| (f.line, f.column));
    out
}

/// `tệp:dòng:cột: mức: thông báo`, dạng mà terminal và IDE bấm vào được.
pub fn format(path: &str, finding: &ScriptFinding, strict: bool) -> String {
    let level = if finding.syntax || strict { "lỗi" } else { "cảnh báo" };
    format!("{path}:{}:{}: {level}: {}", finding.line, finding.column, finding.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, src: &str) -> Vec<(usize, usize, bool)> {
        lint(path, src).iter().map(|f| (f.line, f.column, f.syntax)).collect()
    }

    #[test]
    fn web_apis_report_the_source_line_and_column() {
        let src = "<template><p></p></template>\n<script setup lang=\"ts\">\nfunction go() {\n    const el = document.getElementById('a');\n    el.classList.add('x');\n}\n</script>\n";
        assert_eq!(at("a.sao", src), vec![(4, 16, false), (4, 25, false), (5, 8, false)]);
    }

    #[test]
    fn syntax_errors_point_into_the_sao_file() {
        let src = "<template></template>\n<script setup lang=\"ts\">\nconst a = ;\n</script>\n";
        assert_eq!(at("a.sao", src), vec![(3, 11, true)]);
    }

    #[test]
    fn sao_declarations_inside_the_script_are_not_typescript() {
        let src = "<script setup lang=\"ts\">\n    @vars(a: string = '', b: string = 'é')\n    @props {\n        rows: any[] = []\n    }\n    @const w = window.innerWidth\n    function f() { return a; }\n</script>\n";
        assert_eq!(at("a.sao", src), vec![(6, 16, false)]);
    }

    #[test]
    fn types_outside_the_standard_are_reported() {
        let src = "type Id = bigint;\nlet a: Map<string, Date> = x;\nlet b: Record<string, number>[] = [];\ninterface Set { n: number }\nlet c: Set;\n";
        assert_eq!(at("a.ts", src), vec![(1, 11, false), (2, 8, false), (2, 20, false)]);
    }

    #[test]
    fn comments_strings_local_names_web_files_and_marker_are_ignored() {
        assert_eq!(at("a.ts", "// document.x\nconst s = 'window.location';\n"), vec![]);
        assert_eq!(at("a.ts", "async function f() { const location = await get(); return location.lat; }\n"), vec![]);
        assert_eq!(at("a.web.ts", "document.title = 'x';\n"), vec![]);
        assert_eq!(at("a.ts", "document.title = 'x'; // sao-allow-web: tiêu đề tab\n"), vec![]);
        assert_eq!(at("a.ts", "export const t = () => window.innerWidth;\n"), vec![(1, 24, false)]);
    }
}
