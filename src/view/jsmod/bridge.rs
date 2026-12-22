//! Cầu nối view ↔ module TS: `native_build` dịch module (đồ thị phụ thuộc của mọi view) rồi cài registry này; emitter của view tra tên
//! import (`@import { formatMoney } from '…'`) để sinh lời gọi `JSBridge.call(JSM_x.ex("formatMoney"), […])`.
//! Dùng thread-local như cờ `KOTLIN` của emitter: giữ nguyên chữ ký các hàm biên dịch view; không cài ⇒ hành vi cũ (từ chối import JS).
use super::project::{Graph, Project};
use super::*;
use std::cell::RefCell;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct JsImport {
    pub local: String,
    /// tên export (`default` cho import mặc định, `*` cho `import * as`)
    pub imported: String,
    pub spec: String,
}

/// Một tên import đã phân giải.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub ident: String,
    pub name: String,
    pub is_async: bool,
    /// module nguồn không dịch được binding này (lý do)
    pub unsupported: Option<String>,
}

pub struct State {
    pub project: Project,
    pub graph: Graph,
    pub view_file: PathBuf,
    names: HashMap<String, Resolved>,
    /// các dòng `import` JS/TS của view đang dịch (để dựng lại phần đầu của module script)
    lines: Vec<String>,
    scripts: Vec<ScriptOut>,
}

/// Module Swift sinh cho `<script setup>` của một view: ghi cạnh view nếu view biên dịch thành công.
pub struct ScriptOut {
    pub file: String,
    pub code: String,
    pub warnings: Vec<String>,
}

/// Tên cấp ngoài của script, để view gọi qua `__script`.
pub struct ScriptInfo {
    pub ident: String,
    pub names: Vec<(String, bool)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Mọi import JS/TS (không phải kiểu) trong một dòng `import … from '…';`.
pub fn parse_import_line(line: &str) -> Vec<JsImport> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, line, SourceType::ts()).parse();
    let mut out = Vec::new();
    for st in &ret.program.body {
        let js::Statement::ImportDeclaration(i) = st else { continue };
        if i.import_kind.is_type() {
            continue;
        }
        let spec = i.source.value.display().to_string();
        let Some(specs) = &i.specifiers else { continue };
        for sp in specs {
            match sp {
                js::ImportDeclarationSpecifier::ImportSpecifier(s) if s.import_kind.is_type() => {}
                js::ImportDeclarationSpecifier::ImportSpecifier(s) => out.push(JsImport { local: s.local.name.to_string(), imported: s.imported.name().to_string(), spec: spec.clone() }),
                js::ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => out.push(JsImport { local: s.local.name.to_string(), imported: "default".into(), spec: spec.clone() }),
                js::ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => out.push(JsImport { local: s.local.name.to_string(), imported: "*".into(), spec: spec.clone() }),
            }
        }
    }
    out
}

pub fn install(project: Project, graph: Graph) {
    STATE.with(|s| *s.borrow_mut() = Some(State { project, graph, view_file: PathBuf::new(), names: HashMap::new(), lines: Vec::new(), scripts: Vec::new() }));
}

pub fn uninstall() {
    STATE.with(|s| *s.borrow_mut() = None);
}

pub fn active() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Bắt đầu một view mới: xoá tên đã ghi của view trước, nhớ đường dẫn view (để phân giải `./x`).
pub fn begin_view(file: &std::path::Path) {
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.names.clear();
            st.lines.clear();
            st.scripts.clear();
            st.view_file = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        }
    });
}

/// Ghi các import của một dòng; trả lỗi (thông báo) nếu không phân giải được module.
pub fn record(line: &str) -> Result<(), String> {
    let imports = parse_import_line(line);
    STATE.with(|s| {
        let mut b = s.borrow_mut();
        let Some(st) = b.as_mut() else { return Err("chưa cài cầu nối module".into()) };
        if !st.lines.iter().any(|l| l == line) {
            st.lines.push(line.to_string());
        }
        for im in imports {
            let file = st.project.module_file(&st.view_file, &im.spec);
            let r = match file.as_ref().and_then(|f| st.graph.modules.get(f)) {
                Some((ident, m)) => Resolved {
                    ident: ident.clone(),
                    name: im.imported.clone(),
                    is_async: m.async_exports.contains(&im.imported),
                    unsupported: m.unsupported.get(&im.imported).cloned(),
                },
                None => {
                    let why = match st.project.resolve(&st.view_file, &im.spec) {
                        super::Import::Missing(w) => w,
                        super::Import::Client => "`@saolabs/client` là của client web, native dùng `App` có sẵn".into(),
                        _ => format!("module `{}` không dịch được", im.spec),
                    };
                    Resolved { ident: "JSM_missing".into(), name: im.imported.clone(), is_async: false, unsupported: Some(why) }
                }
            };
            st.names.insert(im.local, r);
        }
        Ok(())
    })
}

pub fn lookup(local: &str) -> Option<Resolved> {
    STATE.with(|s| s.borrow().as_ref().and_then(|st| st.names.get(local).cloned()))
}

/// Mọi đường dẫn module mà các view nhắc tới (điểm vào của đồ thị).
pub fn entries_of(project: &Project, view_file: &std::path::Path, import_lines: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for l in import_lines {
        for im in parse_import_line(l) {
            if let Some(f) = project.module_file(view_file, &im.spec) {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
    }
    out
}

/// Dịch `<script setup>` của view thành module Swift có hàm `__setup(scope)` (chạy một lần cho mỗi view đang hiện) và ghi tên cấp ngoài của
/// nó vào registry: view gọi `__script.ex("tên")` như gọi một import. `scope` là tên của view mà script được đọc.
pub fn script(view: &str, text: &str, scope: &[String]) -> Result<ScriptInfo, String> {
    let shape = super::script_shape(text)?;
    STATE.with(|s| {
        let mut b = s.borrow_mut();
        let Some(st) = b.as_mut() else { return Err("chưa cài cầu nối module".into()) };
        let ident = format!("JSM_script_{view}");
        let mut header: Vec<String> = st.lines.iter().map(|l| l.replace('\n', " ")).collect();
        header.extend(shape.imports.iter().map(|l| l.replace('\n', " ")));
        // getter, không phải bản chụp: `let client` gán sau trong `mounted` vẫn tới được view
        let exports: Vec<String> = shape.names.iter().map(|(n, _)| format!("get {n}() {{ return {n}; }}")).collect();
        let src = format!("{} export function __setup(__scope) {{{}\nreturn {{ {} }};\n}}\n", header.join("; "), shape.body, exports.join(", "));
        let label = format!("<script setup> của {view}");
        let m = st.project.translate_text(&st.view_file, &st.graph, &src, &label, &ident, scope)?;
        if let Some(why) = m.unsupported.get("__setup") {
            return Err(why.clone());
        }
        let ext = if st.project.kotlin.is_some() { "kt" } else { "swift" };
        st.scripts.push(ScriptOut { file: format!("{ident}.{ext}"), code: m.code, warnings: m.warnings });
        for (n, is_async) in &shape.names {
            st.names.insert(n.clone(), Resolved { ident: "__script".into(), name: n.clone(), is_async: *is_async, unsupported: None });
        }
        Ok(ScriptInfo { ident, names: shape.names })
    })
}

/// Lấy các module script đã dịch của view vừa biên dịch.
pub fn take_scripts() -> Vec<ScriptOut> {
    STATE.with(|s| s.borrow_mut().as_mut().map(|st| std::mem::take(&mut st.scripts)).unwrap_or_default())
}
