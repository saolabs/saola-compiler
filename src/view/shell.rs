//! Khung tệp JS đầy đủ của một view: import, cấu hình, interface props (TS), lớp controller, lớp view với khai báo `@vars/@props`,
//! `setUserDefinedConfig`, `setup({…})` và hàm factory. Port của `resources/templates/view.js` + `MainCompiler::buildView`.
//!
//! PHẠM VI: view chỉ có `@vars`/`@props` (có kiểu hoặc không). State, `let/const`, `computed`, `useState`, `@fetch`, `<style>`/`<link>`, wrapper
//! `<blade>` chưa làm (bị từ chối trước khi tới đây). Đầu ra TS dùng các dấu `[TYPE:x]` của mẫu PHP rồi mở/bỏ ở cuối, như PHP.

use super::script::{reindent_base, AssetAttrs, ScriptAsset, ScriptFragments, StyleAsset};
use super::{ViewError, ViewMeta};

/// Một biến của `@vars/@props`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VarDecl {
    pub name: String,
    /// Kiểu đã khai (`a: number`), không có thì `None`.
    pub ty: Option<String>,
    /// Giá trị mặc định nguyên văn (`1`, `'x'`, `[]`); không có thì `None`.
    pub default: Option<String>,
}

/// Một biến state của `@state/@states`: `initial` là biểu thức JS đã dịch (giữ nguyên chữ của tác giả với literal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDecl {
    pub name: String,
    pub ty: Option<String>,
    pub initial: String,
    /// tên setter do người dùng đặt (`[n, update] = useState(0)`); `None` = `setN`
    pub setter: Option<String>,
}

/// `@computed(tên[: kiểu] = biểu_thức)`: `value` là JS đã dịch; `deps` là tên đã khai báo mà biểu thức nhắc tới (đã sắp).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedDecl {
    pub name: String,
    pub ty: Option<String>,
    pub value: String,
    pub deps: Vec<String>,
}

/// Một lệnh khai báo, theo thứ tự nguồn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decl {
    Data(Vec<VarDecl>),
    State(Vec<StateDecl>),
    Computed(Vec<ComputedDecl>),
    /// `@let(x: T = v)` / `@const(x: T = v)`: biến thường của view (không phản ứng), phát đúng thứ tự khai báo.
    Plain { keyword: String, name: String, ty: Option<String>, value: String },
}

/// Tên và hàm của tệp (PHP lấy từ đường dẫn view; ở đây truyền thẳng).
pub struct FileNames<'a> {
    pub view_path: &'a str,
    pub component: &'a str,
    pub factory: &'a str,
    pub format: ViewFormat,
}

/// Dạng JS của view (`CompileOptions::$viewFormat` của PHP). `Descriptor`: object thuần, không import runtime, không `extends`;
/// runtime của client dựng View và truyền App lúc chạy (docs/EXTENSION_ARCHITECTURE §6.8). Thân `setup` y hệt dạng `Class`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewFormat {
    #[default]
    Class,
    Descriptor,
}

impl ViewFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "class" => Some(Self::Class),
            "descriptor" => Some(Self::Descriptor),
            _ => None,
        }
    }
}

const TEMPLATE: &str = r#"import { View, ViewController, app, Application } from '@saolabs/client';
[TYPE_IMPORTS]

[COMPONENT_IMPORTS]

const __VIEW_PATH__ = 'admin.pages.users';
const __VIEW_NAMESPACE__ = 'admin.pages.';
const __VIEW_TYPE__ = 'view';
const __VIEW_CONFIG__ = {
    [VIEW_CONFIG_PLACEHOLDER]
};

[COMPONENT_PROPS_INTERFACE]

class [COMPONENT_NAME]ViewController extends ViewController {
    constructor(view:[TYPE:View]) {
        super(view, __VIEW_PATH__, __VIEW_TYPE__);
        if (typeof (this as [TYPE:any]).setStaticConfig === 'function') {
            (this as [TYPE:any]).setStaticConfig(__VIEW_CONFIG__);
        } else {
            (this as [TYPE:any]).config = __VIEW_CONFIG__;
        }
    }
}

class [COMPONENT_NAME]View extends View {
    constructor(__data__:[TYPE:any] = {}, systemData:[TYPE:any] = {}) {
        super(__VIEW_PATH__, __VIEW_TYPE__, [COMPONENT_NAME]ViewController);
        const App:[TYPE:Application] = app("App") as [TYPE:Application];
        const $view:[TYPE:[COMPONENT_NAME]View] = this;
        const $app:[TYPE:Application] = App;
        const $controller:[TYPE:[COMPONENT_NAME]ViewController] = this.__ctrl__;
        const __STATE__ = this.__ctrl__.states;
        const {__base__, __layout__, __page__, __component__, __template__, __module__, __context__, __partial__, __system__, __env = {}, __helper = {}, __site = {}} = systemData;
        const __VIEW_ID__ = __data__.__SSR_VIEW_ID__ || App.View.generateViewId();

        const useState = (value:[TYPE:any]) => {
            return __STATE__.__useState(value);
        };
        const updateRealState = (state:[TYPE:any]) => {
            __STATE__.__.updateRealState(state);
        };

        const lockUpdateRealState = () => {
            __STATE__.__.lockUpdateRealState();
        };
        const updateStateByKey = (key:[TYPE:string], state:[TYPE:any]) => {
            __STATE__.__.updateStateByKey(key, state);
        };


[COMPONENT_DECLARE_VARIABLES_AND_STATES]

[COMPONENT_SCRIPT_CONTENTS]

        this.__ctrl__.setUserDefinedConfig({
[USER_DEFINED_PROPERTIES_PLACEHOLDER]
        });

        this.__ctrl__.setup({
[VIEW_SETUP_CONFIG_PLACEHOLDER]
        });

    }
}

// Export factory function
export function [FACTORY_FUNCTION_NAME](__data__ = {}, systemData = {}):[TYPE:[COMPONENT_NAME]View] {
    return new [COMPONENT_NAME]View(__data__, systemData);
}
export default [FACTORY_FUNCTION_NAME];"#;

/// Port của `resources/templates/view.descriptor.js` (PHP). Giữ đồng bộ từng ký tự: cổng `gates/file.sh` so với PHP.
const TEMPLATE_DESCRIPTOR: &str = r#"[COMPONENT_IMPORTS]

const __VIEW_PATH__ = 'admin.pages.users';
const __VIEW_NAMESPACE__ = 'admin.pages.';
const __VIEW_TYPE__ = 'view';
const __VIEW_CONFIG__ = {
    [VIEW_CONFIG_PLACEHOLDER]
};

[COMPONENT_PROPS_INTERFACE]

// View mô tả: không import runtime, không kế thừa class. Runtime (client có ViewDescriptor) dựng
// View/ViewController rồi gọi `setup` với this = View, truyền App lúc chạy. Mọi state phải nằm TRONG setup
// (mỗi instance một bản); chỉ hằng bên dưới được dùng chung giữa các instance.
export default {
    path: __VIEW_PATH__,
    type: __VIEW_TYPE__,
    config: __VIEW_CONFIG__,
    setup(__ctx:[TYPE:any]) {
        const {App, view: $view, data: __data__ = {}, systemData = {}} = __ctx;
        const $app = App;
        const $controller = $view.__ctrl__;
        const __STATE__ = $controller.states;
        const {__base__, __layout__, __page__, __component__, __template__, __module__, __context__, __partial__, __system__, __env = {}, __helper = {}, __site = {}} = systemData;
        const __VIEW_ID__ = __data__.__SSR_VIEW_ID__ || App.View.generateViewId();

        const useState = (value:[TYPE:any]) => {
            return __STATE__.__useState(value);
        };
        const updateRealState = (state:[TYPE:any]) => {
            __STATE__.__.updateRealState(state);
        };

        const lockUpdateRealState = () => {
            __STATE__.__.lockUpdateRealState();
        };
        const updateStateByKey = (key:[TYPE:string], state:[TYPE:any]) => {
            __STATE__.__.updateStateByKey(key, state);
        };


[COMPONENT_DECLARE_VARIABLES_AND_STATES]

[COMPONENT_SCRIPT_CONTENTS]

        $controller.setUserDefinedConfig({
[USER_DEFINED_PROPERTIES_PLACEHOLDER]
        });

        $controller.setup({
[VIEW_SETUP_CONFIG_PLACEHOLDER]
        });

    },
};"#;

/// Mọi lệnh khai báo, theo thứ tự nguồn: `@vars/@props` (dữ liệu), `@state/@states` (state), `@computed`.
/// `lower`: dịch một biểu thức nguồn thành JS (đã hạ xuống như `render()`); literal giữ nguyên chữ của tác giả.
/// `reads`: state mà một hàm script đọc, cho `@computed a = ham()`.
/// Dạng cũ, `@let/@const/@useState` và biểu thức lỗi bị từ chối.
pub fn parse_decls(declarations: &[String], lower: &dyn Fn(&str) -> Result<String, ViewError>, reads: &dyn Fn(&str) -> Vec<String>) -> Result<Vec<Decl>, ViewError> {
    use crate::support::extract_parens;
    // tên đã khai báo (cho `deps` của computed)
    let mut known: Vec<String> = Vec::new();
    for d in declarations {
        let kind = decl_kind(d);
        if let Some(inner) = d.find('(').and_then(|o| extract_parens(d, o)) {
            if matches!(kind, "let" | "const") && inner.trim_start().starts_with('[') {
                if let Some((state, _)) = pair_names(inner.trim()) {
                    known.push(state);
                }
                continue;
            }
            for (name, _, _) in entries(inner.trim(), kind)? {
                known.push(name);
            }
        }
    }
    let mut out = Vec::new();
    for d in declarations {
        let kind = decl_kind(d);
        let inner = d.find('(').and_then(|o| extract_parens(d, o)).ok_or_else(|| ViewError::Structure(format!("khai báo `{d}` chưa đóng ngoặc")))?;
        let body = inner.trim();
        match kind {
            "vars" | "props" => {
                let mut vars = Vec::new();
                for (name, ty, default) in entries(body, kind)? {
                    let default = match default {
                        Some(v) => Some(literal_default(&v, &name)?),
                        None => None,
                    };
                    vars.push(VarDecl { name, ty, default });
                }
                out.push(Decl::Data(vars));
            }
            "state" | "states" | "useState" => {
                let mut states = Vec::new();
                for (name, ty, default) in entries(body, kind)? {
                    let raw = default.ok_or_else(|| ViewError::Unsupported(format!("@{kind}: `{name}` thiếu giá trị đầu")))?;
                    states.push(StateDecl { initial: translate(&raw, lower)?, name, ty, setter: None });
                }
                out.push(Decl::State(states));
            }
            "computed" => {
                let mut cs = Vec::new();
                for (name, ty, default) in entries(body, kind)? {
                    let raw = default.ok_or_else(|| ViewError::Unsupported(format!("@computed: `{name}` thiếu biểu thức")))?;
                    let expr = crate::expr::parse_expr(&raw).map_err(|error| ViewError::Expr { source: raw.clone(), error })?;
                    let mut deps = Vec::new();
                    super::emit_js::walk_names(&expr, &mut |n, called| {
                        if n != name && known.iter().any(|k| k == n) {
                            deps.push(n.to_string());
                        }
                        if called {
                            deps.extend(reads(n).into_iter().filter(|r| *r != name));
                        }
                    });
                    deps.sort();
                    deps.dedup();
                    cs.push(ComputedDecl { value: lower(&raw)?, name, ty, deps });
                }
                out.push(Decl::Computed(cs));
            }
            "let" | "const" => {
                // `[state, setter] = useState(đầu)`: state do người dùng đặt tên cả hai; phần tử thứ hai LUÔN là setter
                if body.starts_with('[') {
                    let (name, setter) = pair_names(body).ok_or_else(|| ViewError::Unsupported(format!("@{kind}: `{body}` không phải `[state, setter] = useState(…)`")))?;
                    let rhs = body[find_assignment_top(body).unwrap_or(0) + 1..].trim();
                    let init = rhs.strip_prefix("useState").map(str::trim_start).filter(|r| r.starts_with('(')).and_then(|r| extract_parens(r, 0)).ok_or_else(|| ViewError::Unsupported(format!("@{kind}: vế phải của `{body}` không phải `useState(…)`")))?;
                    let init = init.trim();
                    if init.is_empty() {
                        return Err(ViewError::Unsupported(format!("@{kind}: `useState()` thiếu giá trị đầu")));
                    }
                    out.push(Decl::State(vec![StateDecl { initial: translate(init, lower)?, name, ty: None, setter: Some(setter) }]));
                    continue;
                }
                for (name, ty, default) in entries(body, kind)? {
                    let raw = default.ok_or_else(|| ViewError::Unsupported(format!("@{kind}: `{name}` thiếu giá trị")))?;
                    out.push(Decl::Plain { keyword: kind.to_string(), value: super::emit_js::compact_plus(&translate(&raw, lower)?), name, ty });
                }
            }
            // `@asset(tên = 'đường/dẫn')`: chỉ là ký hiệu (mỗi lần dùng `tên` được hạ thành lời gọi asset), không có dòng khai báo
            "asset" => {}
            other => return Err(ViewError::Unsupported(format!("khung tệp: khai báo @{other} chưa được phát"))),
        }
    }
    Ok(out)
}

/// `[a, b] = …` → `(a, b)`.
fn pair_names(body: &str) -> Option<(String, String)> {
    let eq = find_assignment_top(body)?;
    let lhs = body[..eq].trim().strip_prefix('[')?.strip_suffix(']')?;
    let names: Vec<String> = lhs.split(',').map(|n| n.trim().trim_start_matches('$').to_string()).collect();
    let word = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_');
    (names.len() == 2 && names.iter().all(|n| word(n))).then(|| (names[0].clone(), names[1].clone()))
}

fn find_assignment_top(s: &str) -> Option<usize> {
    crate::support::find_assignment(s)
}

/// Vị trí `}` khớp với `{` đầu chuỗi (bỏ qua nội dung nháy).
fn matching_brace(s: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, '\0');
    let mut prev = '\0';
    for (i, c) in s.char_indices() {
        if quote != '\0' {
            if c == quote && prev != '\\' {
                quote = '\0';
            }
        } else {
            match c {
                '\'' | '"' | '`' => quote = c,
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        prev = c;
    }
    None
}

/// Vị trí `:` đầu tiên ở mức ngoài cùng (ngoài nháy và ngoặc).
fn top_colon(s: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, '\0');
    for (i, c) in s.char_indices() {
        if quote != '\0' {
            if c == quote {
                quote = '\0';
            }
        } else {
            match c {
                '\'' | '"' | '`' => quote = c,
                '{' | '[' | '(' => depth += 1,
                '}' | ']' | ')' => depth -= 1,
                ':' if depth == 0 => return Some(i),
                _ => {}
            }
        }
    }
    None
}

pub(super) fn decl_kind(d: &str) -> &str {
    d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("")
}

/// Giá trị đầu của state: literal giữ chữ của tác giả, biểu thức khác đi qua bộ dịch.
fn translate(raw: &str, lower: &dyn Fn(&str) -> Result<String, ViewError>) -> Result<String, ViewError> {
    match crate::expr::parse_expr(raw) {
        Ok(e) if is_literal(&e) => Ok(literal_default(raw, "state")?),
        _ => lower(raw),
    }
}

/// `(tên, kiểu, giá_trị)` của từng mục: dạng hiện đại `a: T = v, b = w, c`, hoặc dạng cũ `{ a: 1, b: [2] }` (chỉ state).
pub(super) fn entries(body: &str, kind: &str) -> Result<Vec<(String, Option<String>, Option<String>)>, ViewError> {
    use crate::support::{find_assignment, split_top_level};
    let legacy = body.starts_with('{');
    if body.starts_with('[') {
        return Err(ViewError::Unsupported(format!("dạng mảng của @{kind}")));
    }
    let mut out = Vec::new();
    if legacy {
        // `{ a: 1, b = 2 }` hoặc `{ a = 1 }: { a: number; b: string }`: giá trị đầu bằng `:` hoặc `=`; kiểu ở object sau dấu `:`
        let end = matching_brace(body).ok_or_else(|| ViewError::Structure(format!("object @{kind} chưa đóng")))?;
        let types = match body[end + 1..].trim_start().strip_prefix(':') {
            Some(t) => {
                let t = t.trim();
                let te = matching_brace(t).filter(|_| t.starts_with('{')).ok_or_else(|| ViewError::Unsupported(format!("@{kind}: kiểu dạng cũ không phải object")))?;
                let inner = t[1..te].replace(';', ",");
                let mut m = std::collections::HashMap::new();
                for part in super::split_decl_entries(&inner) {
                    let part = part.trim();
                    if part.is_empty() {
                        continue;
                    }
                    let c = top_colon(part).ok_or_else(|| ViewError::Unsupported(format!("@{kind}: mục kiểu `{part}` không có `:`")))?;
                    m.insert(part[..c].trim().trim_end_matches('?').to_string(), part[c + 1..].trim().to_string());
                }
                m
            }
            None => std::collections::HashMap::new(),
        };
        for part in split_top_level(&body[1..end], ",") {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            // tên là phần đầu cho tới `:` hoặc `=` đầu tiên ở mức ngoài cùng
            let (sep, is_eq) = match (top_colon(part), find_assignment(part)) {
                (Some(c), Some(e)) if e < c => (e, true),
                (Some(c), _) => (c, false),
                (None, Some(e)) => (e, true),
                (None, None) => (part.len(), false),
            };
            let _ = is_eq;
            let name = part[..sep].trim().trim_matches(['\'', '"']).trim_start_matches('$');
            if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                return Err(ViewError::Unsupported(format!("@{kind}: khoá `{name}` chưa được hỗ trợ")));
            }
            let default = (sep < part.len()).then(|| part[sep + 1..].trim().to_string());
            out.push((name.to_string(), types.get(name).cloned(), default));
        }
        return Ok(out);
    }
    for entry in super::split_decl_entries(body) {
        let entry = entry.trim();
        let eq = find_assignment(entry);
        let (head, default) = match eq {
            Some(i) => (entry[..i].trim(), Some(entry[i + 1..].trim().to_string())),
            None => (entry, None),
        };
        let (name, ty) = match head.find(':') {
            Some(c) => (head[..c].trim(), Some(head[c + 1..].trim().to_string())),
            None => (head, None),
        };
        let name = name.trim_start_matches('$');
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(ViewError::Unsupported(format!("@{kind}: tên `{name}` chưa được hỗ trợ")));
        }
        if default.as_deref().is_some_and(str::is_empty) {
            return Err(ViewError::Unsupported(format!("@{kind}: `{name}` thiếu giá trị sau `=`")));
        }
        out.push((name.to_string(), ty, default));
    }
    Ok(out)
}

/// Mặc định chỉ nhận literal (chuỗi, số, bool, null, mảng/object rỗng hoặc của literal): PHP đưa giá trị qua `convertPhpToJs`, các dạng khác chưa port.
/// Mảng/object KHÔNG rỗng được PHP in lại theo kiểu JSON (`[1, "a"]`, `{"k": 1}`); còn lại giữ nguyên chữ viết của tác giả.
fn literal_default(v: &str, name: &str) -> Result<String, ViewError> {
    let Ok(e) = crate::expr::parse_expr(v) else {
        return Err(ViewError::Unsupported(format!("giá trị mặc định của `{name}` không phải literal đơn giản: `{v}`")));
    };
    if !is_literal(&e) {
        return Err(ViewError::Unsupported(format!("giá trị mặc định của `{name}` không phải literal đơn giản: `{v}`")));
    }
    use crate::expr::Expr;
    Ok(match &e {
        Expr::Array(xs) if !xs.is_empty() => super::emit_js::json_literal(&e).unwrap_or_else(|| v.to_string()),
        Expr::Object(es) if !es.is_empty() => super::emit_js::json_literal(&e).unwrap_or_else(|| v.to_string()),
        _ => v.to_string(),
    })
}

fn is_literal(e: &crate::expr::Expr) -> bool {
    use crate::expr::{Expr, ObjectEntry, ObjectKey};
    match e {
        Expr::Null | Expr::Bool(_) | Expr::Num(_) | Expr::Str(_) => true,
        Expr::Unary { expr, .. } => matches!(&**expr, Expr::Num(_)),
        Expr::Array(xs) => xs.iter().all(is_literal),
        Expr::Object(es) => es.iter().all(|x| matches!(x, ObjectEntry::Pair(ObjectKey::Ident(_) | ObjectKey::Str(_), v) if is_literal(v))),
        _ => false,
    }
}

/// `inferPropType` của PHP, dùng cho interface khi biến không khai kiểu mà có mặc định.
fn infer_prop_type(v: &str) -> String {
    let v = v.trim();
    if v.is_empty() || v == "null" || v == "undefined" {
        "any".into()
    } else if v == "true" || v == "false" {
        "boolean".into()
    } else if v.starts_with('[') {
        "any[]".into()
    } else if v.starts_with('{') {
        "Record<string, any>".into()
    } else if v.parse::<f64>().is_ok() && v.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '.') {
        "number".into()
    } else if v.len() >= 2 && v.starts_with(['"', '\'', '`']) && v.ends_with(v.chars().next().unwrap()) {
        "string".into()
    } else {
        "any".into()
    }
}

/// Dòng khai báo của khung (đã thụt 4 như `generateWrapperDeclarations`; khung sẽ cộng thêm 4), theo thứ tự lệnh khai báo trong nguồn.
fn declare_lines(decls: &[Decl], ts: bool) -> Vec<String> {
    let mut lines = vec![if ts { "    const __UPDATE_DATA_TRAIT__: any = {};".to_string() } else { "    const __UPDATE_DATA_TRAIT__ = {};".to_string() }];
    let (mut traits, mut names) = (Vec::new(), Vec::new());
    for decl in decls {
        match decl {
            Decl::Data(vars) => {
                let parts: Vec<String> = vars.iter().map(|v| format!("{}{}", v.name, v.default.as_ref().map(|d| format!(" = {d}")).unwrap_or_default())).collect();
                for v in vars {
                    traits.push(if ts {
                        format!("    __UPDATE_DATA_TRAIT__.{0} = (__next: any) => {{ {0} = __next; updateStateByKey('{0}', __next); }};", v.name)
                    } else {
                        format!("    __UPDATE_DATA_TRAIT__.{0} = __next => {{ {0} = __next; updateStateByKey('{0}', __next); }};", v.name)
                    });
                    names.push(v.name.clone());
                }
                if !parts.is_empty() {
                    let binding = if ts {
                        let fields: Vec<String> = vars.iter().map(|v| format!("{}{}: {}", v.name, if v.default.is_some() { "?" } else { "" }, v.ty.as_deref().unwrap_or("any"))).collect();
                        format!(": {{ {} }}", fields.join("; "))
                    } else {
                        String::new()
                    };
                    lines.push(format!("    let {{{}}}{binding} = __data__;", parts.join(", ")));
                    for v in vars {
                        lines.push(format!("    __STATE__.__.register('{0}', {0});", v.name));
                    }
                }
            }
            Decl::State(states) => {
                for st in states {
                    let (k, ty) = (&st.name, if ts { format!(": {}", st.ty.as_deref().unwrap_or("any")) } else { String::new() });
                    let setter = st.setter.clone().unwrap_or_else(|| format!("set{}", crate::support::php::ucfirst(k)));
                    lines.extend([
                        format!("    const set${k} = __STATE__.__.register('{k}');"),
                        format!("    let {k}{ty} = {};", st.initial),
                        format!("    const {setter} = (state{ty}) => {{"),
                        format!("        {k} = state;"),
                        format!("        set${k}(state);"),
                        "    };".into(),
                        format!("    __STATE__.__.setters.{setter} = {setter};"),
                        format!("    __STATE__.__.setters.{k} = {setter};"),
                        format!("    const update${k} = (value{ty}) => {{"),
                        "        if(__STATE__.__.canUpdateStateByKey){".into(),
                        format!("            updateStateByKey('{k}', value);"),
                        format!("            {k} = value;"),
                        "        }".into(),
                        "    };".into(),
                    ]);
                }
            }
            Decl::Plain { keyword, name, ty, value } => {
                let ty = if ts { ty.as_ref().map(|t| format!(": {t}")).unwrap_or_default() } else { String::new() };
                lines.push(format!("    {keyword} {name}{ty} = {value};"));
            }
            // computed được phát SAU mọi khai báo còn lại (PHP gom chúng cuối khối, không theo thứ tự nguồn)
            Decl::Computed(_) => {}
        }
    }
    for decl in decls {
        if let Decl::Computed(cs) = decl {
            for c in cs {
                let ret = if ts { c.ty.as_ref().map(|t| format!(": {t}")).unwrap_or_default() } else { String::new() };
                let deps: Vec<String> = c.deps.iter().map(|d| format!("\"{d}\"")).collect();
                lines.push(format!("    const get${0} = __STATE__.__.computed('{0}', (){ret} => {1}, [{2}]);", c.name, c.value, deps.join(",")));
            }
        }
    }
    lines.extend(traits);
    let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    lines.push(format!("    const __VARIABLE_LIST__{} = [{}];", if ts { ": any" } else { "" }, quoted.join(", ")));
    lines
}

/// `generateStateUpdates`: gọi `update$x(giá_trị)` trong `commitConstructorData`; literal mảng/object đã cấp phát ở constructor nên chỉ truyền lại chính biến.
fn state_updates(decls: &[Decl]) -> String {
    let mut out = Vec::new();
    for st in states_of(decls) {
        let words = outside_quotes_words(&st.initial, false);
        let literal = st.initial.trim_start().starts_with(['[', '{']) && !st.initial.contains('`') && words.iter().all(|w| matches!(w.as_str(), "true" | "false" | "null" | "undefined"));
        out.push(format!("update${}({});", st.name, if literal { st.name.as_str() } else { st.initial.as_str() }));
    }
    out.join("\n            ")
}

/// `generateDataStateUpdates`: state mà giá trị đầu nhắc tới biến dữ liệu được tính lại khi dữ liệu đổi.
fn data_state_updates(decls: &[Decl]) -> String {
    let data: std::collections::HashSet<&str> = decls.iter().filter_map(|d| if let Decl::Data(v) = d { Some(v) } else { None }).flatten().map(|v| v.name.as_str()).collect();
    let mut out = Vec::new();
    for st in states_of(decls) {
        let mut deps: Vec<String> = outside_quotes_words(&st.initial, true).into_iter().filter(|w| data.contains(w.as_str())).collect();
        deps.sort();
        deps.dedup();
        if deps.is_empty() {
            continue;
        }
        let conds: Vec<String> = deps.iter().map(|d| format!("data.hasOwnProperty('{d}')")).collect();
        out.push(format!("if ({}) {{ update${}({}); }}", conds.join(" || "), st.name, st.initial));
    }
    out.join("\n            ")
}

fn states_of(decls: &[Decl]) -> impl Iterator<Item = &StateDecl> {
    decls.iter().filter_map(|d| if let Decl::State(v) = d { Some(v) } else { None }).flatten()
}

/// Các từ định danh `[A-Za-z_$][\w$]*` ngoài chuỗi nháy (kể cả template literal khi `backticks`).
fn outside_quotes_words(s: &str, backticks: bool) -> Vec<String> {
    let strip = if backticks { crate::rx!(r#"(?-u)'[^']*'|"[^"]*"|`[^`]*`"#) } else { crate::rx!(r#"(?-u)'[^']*'|"[^"]*""#) };
    let clean = strip.replace_all(s.as_bytes(), &b""[..]).into_owned();
    let word = crate::rx!(r"(?-u)[A-Za-z_$][\w$\x80-\xff]*");
    word.find_iter(&clean).map(|m| crate::support::php::to_string(m.as_bytes())).collect()
}

fn props_interface(decls: &[Decl], component: &str) -> String {
    let mut fields = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for v in decls.iter().filter_map(|d| if let Decl::Data(v) = d { Some(v) } else { None }).flatten() {
        if !seen.insert(v.name.clone()) {
            continue;
        }
        let ty = v.ty.clone().unwrap_or_else(|| v.default.as_deref().map(infer_prop_type).unwrap_or_else(|| "any".into()));
        fields.push(format!("    {}?: {ty};", v.name));
    }
    let body = if fields.is_empty() { String::new() } else { format!("{}\n", fields.join("\n")) };
    format!("/**\n * Props của view — sinh tự động từ @props/@vars, không sửa tay.\n * Optional hết vì khai báo nào cũng có default.\n */\nexport interface {component}Props {{\n{body}    /** viewId server gán khi hydrate */\n    __SSR_VIEW_ID__?: string;\n    [key: string]: any;\n}}\n")
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).expect("chuỗi luôn mã hoá được")
}

/// `"id":"…","className":"…","attributes":{…}` (chỉ phần không rỗng), như `buildAssets`.
fn asset_extra(a: &AssetAttrs) -> Vec<String> {
    let mut out = Vec::new();
    if !a.id.is_empty() {
        out.push(format!("\"id\":\"{}\"", a.id));
    }
    if !a.class_name.is_empty() {
        out.push(format!("\"className\":\"{}\"", a.class_name));
    }
    if !a.attributes.is_empty() {
        let items: Vec<String> = a.attributes.iter().map(|(k, v)| format!("{}:{}", json_str(k), v.as_deref().map(json_str).unwrap_or_else(|| "true".into()))).collect();
        out.push(format!("\"attributes\":{{{}}}", items.join(",")));
    }
    out
}

/// `scripts: […]`, `styles: […]`, `resources: […]` của `setup({…})` (dòng đầu không thụt, như `buildAssets`).
fn assets_lines(scripts: &[ScriptAsset], styles: &[StyleAsset]) -> (String, String, String) {
    let mut sc = Vec::new();
    let mut resources = Vec::new();
    for sa in scripts {
        match sa {
            ScriptAsset::Code { content, attrs } => {
                let mut parts = vec!["\"type\":\"code\"".to_string(), format!("\"content\":{}", json_str(content))];
                parts.extend(asset_extra(attrs));
                sc.push(format!("{{{}}}", parts.join(",")));
            }
            ScriptAsset::Src { src, attrs } => {
                let mut parts = vec!["\"type\":\"src\"".to_string(), format!("\"src\":\"{src}\"")];
                parts.extend(asset_extra(attrs));
                sc.push(format!("{{{}}}", parts.join(",")));
            }
        }
    }
    // resources: script src rồi link href, `uuid` đánh số theo số resource đã có
    for sa in scripts {
        if let ScriptAsset::Src { src, attrs } = sa {
            resources.push(resource("script", resources.len(), vec![("src".into(), Some(src.clone()))], attrs));
        }
    }
    let mut st = Vec::new();
    for sa in styles {
        match sa {
            StyleAsset::Code { content, attrs } => {
                let mut parts = vec!["\"type\":\"code\"".to_string(), format!("\"content\":{}", json_str(content))];
                parts.extend(asset_extra(attrs));
                st.push(format!("{{{}}}", parts.join(",")));
            }
            StyleAsset::Href { href, attrs } => {
                let mut parts = vec!["\"type\":\"href\"".to_string(), format!("\"href\":\"{href}\"")];
                parts.extend(asset_extra(attrs));
                st.push(format!("{{{}}}", parts.join(",")));
            }
        }
    }
    for sa in styles {
        if let StyleAsset::Href { href, attrs } = sa {
            resources.push(resource("link", resources.len(), vec![("rel".into(), Some("stylesheet".into())), ("href".into(), Some(href.clone()))], attrs));
        }
    }
    (format!("scripts: [{}]", sc.join(",")), format!("styles: [{}]", st.join(",")), format!("resources: [{}]", resources.join(",")))
}

fn resource(tag: &str, n: usize, head: Vec<(String, Option<String>)>, a: &AssetAttrs) -> String {
    let mut attrs = head;
    attrs.extend(a.attributes.iter().cloned());
    if !a.id.is_empty() {
        attrs.push(("id".into(), Some(a.id.clone())));
    }
    if !a.class_name.is_empty() {
        attrs.push(("class".into(), Some(a.class_name.clone())));
    }
    let items: Vec<String> = attrs.iter().map(|(k, v)| format!("{}:{}", json_str(k), v.as_deref().map(json_str).unwrap_or_else(|| "true".into()))).collect();
    format!("{{\"tag\":\"{tag}\",\"uuid\":\"{tag}-{n}\",\"attrs\":{{{}}}}}", items.join(","))
}

/// `__VIEW_CONFIG__` với thụt lề của PHP (đoạn sau `    ` đầu tiên).
fn config_text(meta: &ViewMeta) -> String {
    let b = |v: bool| if v { "true" } else { "false" };
    let list = |v: &[String]| format!("[{}]", v.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(","));
    let sections = if meta.sections.is_empty() {
        "{}".to_string()
    } else {
        let parts: Vec<String> = meta
            .sections
            .iter()
            .map(|s| {
                format!(
                    "        \"{}\":{{\n            \"type\":\"{}\",\n            \"preloader\":{},\n            \"useVars\":{},\n            \"script\":{{}}\n        }}",
                    s.name,
                    if s.long { "long" } else { "short" },
                    b(s.preloader),
                    b(s.use_vars)
                )
            })
            .collect();
        format!("{{\n{}\n    }}", parts.join(",\n"))
    };
    format!(
        "hasSuperView: {},\n    viewType: 'view',\n    sections: {sections},\n    wrapperConfig: {{ enable: false, tag: null, subscribe: true, attributes: {{}} }},\n    hasAwaitData: {},\n    hasFetchData: false,\n    usesVars: {},\n    hasSections: {},\n    hasSectionPreload: {},\n    hasPrerender: {},\n    renderLongSections: {},\n    renderSections: [],\n    prerenderSections: {}{}",
        b(meta.has_super_view),
        b(meta.has_await),
        b(meta.uses_vars),
        b(meta.has_sections),
        b(meta.sections.iter().any(|s| s.preloader)),
        b(meta.has_prerender),
        list(&meta.render_long_sections),
        list(&meta.prerender_sections),
        meta.cache.as_ref().map(|c| format!(",\n    cache: {c}")).unwrap_or_default()
    )
}

/// Lắp tệp đầy đủ. `render` là thân `render()` ở dạng cuối (từ `let parentElement…` đến `]);`, đã thụt 12).
pub fn compose(names: &FileNames, decls: &[Decl], meta: &ViewMeta, script: &ScriptFragments, render: &str, ts: bool, scripts: &[ScriptAsset], styles: &[StyleAsset]) -> String {
    let (scripts_line, styles_line, resources_line) = assets_lines(scripts, styles);
    let decl_lines = declare_lines(decls, ts);
    let has_states = states_of(decls).next().is_some();
    let (commit, data_updates, lock) = (state_updates(decls), data_state_updates(decls), if has_states { "lockUpdateRealState();" } else { "" });
    let raw = format!("{}\n", decl_lines.join("\n"));
    let declare = indent_non_empty(&raw, "    ");

    let config_this = if ts { "this: ViewConfigThis" } else { "" };
    let update_params = if ts { "this: ViewConfigThis, data: any" } else { "data" };
    let item_params = if ts { "this: ViewConfigThis, key: string, value: any" } else { "key, value" };
    // phần cố định của `setup({…})` viết với gốc thụt 8 như PHP rồi `reindentBase(…, 8, 12)`
    let head = format!(
        "        superView: {},\n        subscribe: true,\n        fetch: null,\n        data: __data__,\n        viewId: __VIEW_ID__,\n        path: __VIEW_PATH__,\n        {scripts_line},\n        {styles_line},\n        {resources_line},\n        commitConstructorData: function({config_this}) {{\n            // Then update states from data\n            {commit}\n            // Finally lock state updates\n            {lock}\n        }},\n        updateVariableData: function({update_params}) {{\n            // Update all variables first\n            for (const key in data) {{\n                if (data.hasOwnProperty(key)) {{\n                    // Call updateVariableItemData directly from config\n                    if (typeof this.config.updateVariableItemData === 'function') {{\n                        this.config.updateVariableItemData.call(this, key, data[key]);\n                    }}\n                }}\n            }}\n            // Re-derive CHỈ state phụ thuộc data — state literal của instance KHÔNG reset\n            {data_updates}\n            // Finally lock state updates\n            {lock}\n        }},\n        updateVariableItemData: function({item_params}) {{\n            (this.data ??= {{}})[key] = value;\n            if (typeof __UPDATE_DATA_TRAIT__[key] === \"function\") {{\n                __UPDATE_DATA_TRAIT__[key](value);\n            }}\n        }},\n        prerender: ",
        meta.super_view
    );
    let setup = format!("{},\n            render: function () {{\n{render}\n            }}", reindent_base(&format!("{head}{}", meta.prerender), 8, 12));

    let mut out = match names.format {
        ViewFormat::Class => TEMPLATE,
        ViewFormat::Descriptor => TEMPLATE_DESCRIPTOR,
    }
    .to_string();
    let namespace = {
        // đường dẫn view chuẩn là dấu chấm (`admin.pages.users`, như laravel-rust); dạng `/` (`web/home/index`) vẫn nhận để tương thích
        let sep = if names.view_path.contains('/') { '/' } else { '.' };
        let mut parts: Vec<&str> = names.view_path.split(sep).collect();
        if parts.len() > 1 {
            parts.pop();
            format!("{}{sep}", parts.join(&sep.to_string()))
        } else {
            String::new()
        }
    };
    out = out
        .replace("[COMPONENT_NAME]", names.component)
        .replace("[FACTORY_FUNCTION_NAME]", names.factory)
        .replace("const __VIEW_PATH__ = 'admin.pages.users';", &format!("const __VIEW_PATH__ = '{}';", names.view_path))
        .replace("const __VIEW_NAMESPACE__ = 'admin.pages.';", &format!("const __VIEW_NAMESPACE__ = '{namespace}';"))
        .replace("[VIEW_CONFIG_PLACEHOLDER]", &config_text(meta))
        .replace("[COMPONENT_DECLARE_VARIABLES_AND_STATES]", &declare);
    let interface = if ts { props_interface(decls, names.component) } else { String::new() };
    out = if interface.is_empty() { out.replace("[COMPONENT_PROPS_INTERFACE]\n", "").replace("[COMPONENT_PROPS_INTERFACE]", "") } else { out.replace("[COMPONENT_PROPS_INTERFACE]", &interface) };
    out = out.replace("[USER_DEFINED_PROPERTIES_PLACEHOLDER]", &script.user_defined).replace("[VIEW_SETUP_CONFIG_PLACEHOLDER]", &setup);
    out = if ts { out.replace("[TYPE_IMPORTS]", "import type { ViewConfigThis } from '@saolabs/client';") } else { out.replace("[TYPE_IMPORTS]\n", "").replace("[TYPE_IMPORTS]", "") };
    out = if script.imports.trim().is_empty() { out.replace("[COMPONENT_IMPORTS]\n", "").replace("[COMPONENT_IMPORTS]", "") } else { out.replace("[COMPONENT_IMPORTS]", &script.imports) };
    out = if script.body.trim().is_empty() { out.replace("[COMPONENT_SCRIPT_CONTENTS]\n", "").replace("[COMPONENT_SCRIPT_CONTENTS]", "") } else { out.replace("[COMPONENT_SCRIPT_CONTENTS]", &with_emit(&script.body)) };
    type_markers(&out, ts)
}

/// `emit('ev', …)` trần trong script = `$view.emit(…)` (kênh con→cha), như trong template. Chỉ thêm khi script gọi nó
/// mà không tự khai báo, để đầu ra của view khác không đổi.
fn with_emit(body: &str) -> String {
    let calls = body.match_indices("emit(").any(|(i, _)| !body[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$' || c == '.'));
    let declared = ["function emit", "const emit", "let emit", "var emit"].iter().any(|d| body.contains(d));
    if !calls || declared {
        return body.to_string();
    }
    let indent: String = body.lines().find(|l| !l.trim().is_empty()).map(|l| l.chars().take_while(|c| c.is_whitespace()).collect()).unwrap_or_default();
    format!("{indent}const emit = (event:[TYPE:string], ...args:[TYPE:any[]]) => $view.emit(event, ...args);\n{body}")
}

/// `indentNonEmpty`: thêm `prefix` vào dòng không rỗng.
fn indent_non_empty(text: &str, prefix: &str) -> String {
    text.split('\n').map(|l| if l.trim().is_empty() { l.to_string() } else { format!("{prefix}{l}") }).collect::<Vec<_>>().join("\n")
}

/// `processTypeMarkers` (TS: `:[TYPE:x]` → `: x`, `as [TYPE:x]` → `as x`) hoặc `removeTypeMarkers` (JS: bỏ cả hai).
fn type_markers(code: &str, ts: bool) -> String {
    let colon = crate::rx!(r"(?-u):\[TYPE:([^\]]+)\]");
    let cast = crate::rx!(r"(?-u)\s+as \[TYPE:([^\]]+)\]");
    let tscast = crate::rx!(r"(?-u)as \[TYPE:([^\]]+)\]");
    let b = code.as_bytes();
    let r = if ts {
        let r = colon.replace_all(b, &b": $1"[..]).into_owned();
        tscast.replace_all(&r, &b"as $1"[..]).into_owned()
    } else {
        let r = colon.replace_all(b, &b""[..]).into_owned();
        cast.replace_all(&r, &b""[..]).into_owned()
    };
    crate::support::php::to_string(&r)
}

/// Từ rác mà `extractUseStateVariables` của PHP đưa vào danh sách "biến state" (nên cũng vào phép tính `useVars` của section): giá trị đầu của
/// `@state/@states` khi nó chỉ là MỘT từ trần (`null`, `false`, `true`, `undefined`, `this`…), và `setState` khi có ít nhất một state.
pub fn state_junk_words(declarations: &[String]) -> Vec<String> {
    use crate::support::extract_parens;
    let mut out = Vec::new();
    let mut any = false;
    for d in declarations {
        let kind = decl_kind(d);
        if !matches!(kind, "state" | "states") {
            continue;
        }
        let Some(inner) = d.find('(').and_then(|o| extract_parens(d, o)) else { continue };
        let Ok(es) = entries(inner.trim(), kind) else { continue };
        for (_, _, default) in es {
            any = true;
            if let Some(v) = default {
                let v = v.trim();
                if v.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$') && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
                    out.push(v.to_string());
                }
            }
        }
    }
    if any {
        out.push("setState".into());
    }
    out
}

#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn view_format_parse_va_mac_dinh() {
        assert_eq!(ViewFormat::default(), ViewFormat::Class);
        assert_eq!(ViewFormat::parse("Descriptor"), Some(ViewFormat::Descriptor));
        assert_eq!(ViewFormat::parse("class"), Some(ViewFormat::Class));
        assert_eq!(ViewFormat::parse("abc"), None);
    }

    #[test]
    fn mau_descriptor_khong_import_va_khong_extends() {
        assert!(!TEMPLATE_DESCRIPTOR.lines().any(|l| l.starts_with("import ")));
        assert!(!TEMPLATE_DESCRIPTOR.contains("extends"));
        assert!(!TEMPLATE_DESCRIPTOR.contains("@saolabs/client"));
        assert!(TEMPLATE_DESCRIPTOR.contains("export default {"));
        assert!(TEMPLATE.contains("extends ViewController")); // dạng cũ không đổi
    }

    #[test]
    fn emit_tran_trong_script_tro_ve_view() {
        let body = "        function send() {\n            emit('send', 1);\n        }";
        let out = with_emit(body);
        assert!(out.starts_with("        const emit = (event:[TYPE:string], ...args:[TYPE:any[]]) => $view.emit(event, ...args);\n"), "{out}");
        // không gọi, gọi qua đối tượng, hay tự khai báo: giữ nguyên
        for same in ["        x();", "        $view.emit('a');", "        bus.emit('a');", "        function emit(a) {}\n        emit(1);"] {
            assert_eq!(with_emit(same), same);
        }
    }
}
