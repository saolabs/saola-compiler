//! Khung tệp JS đầy đủ của một view: import, cấu hình, interface props (TS), lớp controller, lớp view với khai báo `@vars/@props`,
//! `setUserDefinedConfig`, `setup({…})` và hàm factory. Port của `resources/templates/view.js` + `MainCompiler::buildView`.
//!
//! PHẠM VI: view chỉ có `@vars`/`@props` (có kiểu hoặc không). State, `let/const`, `computed`, `useState`, `@fetch`, `<style>`/`<link>`, wrapper
//! `<blade>` chưa làm (bị từ chối trước khi tới đây). Đầu ra TS dùng các dấu `[TYPE:x]` của mẫu PHP rồi mở/bỏ ở cuối, như PHP.

use super::script::{reindent_base, ScriptFragments};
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

/// Tên và hàm của tệp (PHP lấy từ đường dẫn view; ở đây truyền thẳng).
pub struct FileNames<'a> {
    pub view_path: &'a str,
    pub component: &'a str,
    pub factory: &'a str,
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

/// `@vars(a: number = 1, b = 'x', c)` / `@props(…)` → danh sách biến. Dạng cũ (`{ a = 1 }: {…}`, `[…]`, mục tuỳ chọn `b?: T`) bị từ chối.
pub fn parse_var_decls(declarations: &[String]) -> Result<Vec<Vec<VarDecl>>, ViewError> {
    use crate::support::{extract_parens, find_assignment};
    let mut out = Vec::new();
    for d in declarations {
        let kind = d.trim_start_matches('@').split(|c: char| c == '(' || c.is_whitespace()).next().unwrap_or("");
        if !matches!(kind, "vars" | "props") {
            continue;
        }
        let inner = d.find('(').and_then(|o| extract_parens(d, o)).ok_or_else(|| ViewError::Structure(format!("khai báo `{d}` chưa đóng ngoặc")))?;
        let body = inner.trim();
        if body.starts_with('{') || body.starts_with('[') {
            return Err(ViewError::Unsupported(format!("dạng cũ của @{kind}: `{}`", body.chars().take(30).collect::<String>())));
        }
        let mut vars = Vec::new();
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
                return Err(ViewError::Unsupported(format!("@{kind}: tên biến `{name}` chưa được hỗ trợ")));
            }
            if default.as_deref().is_some_and(str::is_empty) {
                return Err(ViewError::Unsupported(format!("@{kind}: `{name}` thiếu giá trị mặc định sau `=`")));
            }
            let default = match default {
                Some(v) => Some(literal_default(&v, name)?),
                None => None,
            };
            vars.push(VarDecl { name: name.to_string(), ty, default });
        }
        out.push(vars);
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

/// Dòng khai báo biến của khung (đã thụt 4 như `generateWrapperDeclarations`; khung sẽ cộng thêm 4).
fn declare_lines(groups: &[Vec<VarDecl>], ts: bool) -> (Vec<String>, Vec<String>) {
    let mut lines = vec![if ts { "    const __UPDATE_DATA_TRAIT__: any = {};".to_string() } else { "    const __UPDATE_DATA_TRAIT__ = {};".to_string() }];
    let (mut traits, mut names) = (Vec::new(), Vec::new());
    for vars in groups {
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
    lines.extend(traits);
    let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    lines.push(format!("    const __VARIABLE_LIST__{} = [{}];", if ts { ": any" } else { "" }, quoted.join(", ")));
    (lines, names)
}

fn props_interface(groups: &[Vec<VarDecl>], component: &str) -> String {
    let mut fields = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for v in groups.iter().flatten() {
        if !seen.insert(v.name.clone()) {
            continue;
        }
        let ty = v.ty.clone().unwrap_or_else(|| v.default.as_deref().map(infer_prop_type).unwrap_or_else(|| "any".into()));
        fields.push(format!("    {}?: {ty};", v.name));
    }
    let body = if fields.is_empty() { String::new() } else { format!("{}\n", fields.join("\n")) };
    format!("/**\n * Props của view — sinh tự động từ @props/@vars, không sửa tay.\n * Optional hết vì khai báo nào cũng có default.\n */\nexport interface {component}Props {{\n{body}    /** viewId server gán khi hydrate */\n    __SSR_VIEW_ID__?: string;\n    [key: string]: any;\n}}\n")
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
        "hasSuperView: {},\n    viewType: 'view',\n    sections: {sections},\n    wrapperConfig: {{ enable: false, tag: null, subscribe: true, attributes: {{}} }},\n    hasAwaitData: {},\n    hasFetchData: false,\n    usesVars: {},\n    hasSections: {},\n    hasSectionPreload: {},\n    hasPrerender: {},\n    renderLongSections: {},\n    renderSections: [],\n    prerenderSections: {}",
        b(meta.has_super_view),
        b(meta.has_await),
        b(meta.uses_vars),
        b(meta.has_sections),
        b(meta.sections.iter().any(|s| s.preloader)),
        b(meta.has_prerender),
        list(&meta.render_long_sections),
        list(&meta.prerender_sections)
    )
}

/// Lắp tệp đầy đủ. `render` là thân `render()` ở dạng cuối (từ `let parentElement…` đến `]);`, đã thụt 12).
pub fn compose(names: &FileNames, groups: &[Vec<VarDecl>], meta: &ViewMeta, script: &ScriptFragments, render: &str, ts: bool) -> String {
    let (decl_lines, _names) = declare_lines(groups, ts);
    let raw = format!("{}\n", decl_lines.join("\n"));
    let declare = indent_non_empty(&raw, "    ");

    let config_this = if ts { "this: ViewConfigThis" } else { "" };
    let update_params = if ts { "this: ViewConfigThis, data: any" } else { "data" };
    let item_params = if ts { "this: ViewConfigThis, key: string, value: any" } else { "key, value" };
    // phần cố định của `setup({…})` viết với gốc thụt 8 như PHP rồi `reindentBase(…, 8, 12)`
    let head = format!(
        "        superView: {},\n        subscribe: true,\n        fetch: null,\n        data: __data__,\n        viewId: __VIEW_ID__,\n        path: __VIEW_PATH__,\n        scripts: [],\n        styles: [],\n        resources: [],\n        commitConstructorData: function({config_this}) {{\n            // Then update states from data\n            \n            // Finally lock state updates\n            \n        }},\n        updateVariableData: function({update_params}) {{\n            // Update all variables first\n            for (const key in data) {{\n                if (data.hasOwnProperty(key)) {{\n                    // Call updateVariableItemData directly from config\n                    if (typeof this.config.updateVariableItemData === 'function') {{\n                        this.config.updateVariableItemData.call(this, key, data[key]);\n                    }}\n                }}\n            }}\n            // Re-derive CHỈ state phụ thuộc data — state literal của instance KHÔNG reset\n            \n            // Finally lock state updates\n            \n        }},\n        updateVariableItemData: function({item_params}) {{\n            (this.data ??= {{}})[key] = value;\n            if (typeof __UPDATE_DATA_TRAIT__[key] === \"function\") {{\n                __UPDATE_DATA_TRAIT__[key](value);\n            }}\n        }},\n        prerender: ",
        meta.super_view
    );
    let setup = format!("{},\n            render: function () {{\n{render}\n            }}", reindent_base(&format!("{head}{}", meta.prerender), 8, 12));

    let mut out = TEMPLATE.to_string();
    let namespace = {
        let mut parts: Vec<&str> = names.view_path.split('.').collect();
        if parts.len() > 1 {
            parts.pop();
            format!("{}.", parts.join("."))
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
    let interface = if ts { props_interface(groups, names.component) } else { String::new() };
    out = if interface.is_empty() { out.replace("[COMPONENT_PROPS_INTERFACE]\n", "").replace("[COMPONENT_PROPS_INTERFACE]", "") } else { out.replace("[COMPONENT_PROPS_INTERFACE]", &interface) };
    out = out.replace("[USER_DEFINED_PROPERTIES_PLACEHOLDER]", &script.user_defined).replace("[VIEW_SETUP_CONFIG_PLACEHOLDER]", &setup);
    out = if ts { out.replace("[TYPE_IMPORTS]", "import type { ViewConfigThis } from '@saolabs/client';") } else { out.replace("[TYPE_IMPORTS]\n", "").replace("[TYPE_IMPORTS]", "") };
    out = if script.imports.trim().is_empty() { out.replace("[COMPONENT_IMPORTS]\n", "").replace("[COMPONENT_IMPORTS]", "") } else { out.replace("[COMPONENT_IMPORTS]", &script.imports) };
    out = if script.body.trim().is_empty() { out.replace("[COMPONENT_SCRIPT_CONTENTS]\n", "").replace("[COMPONENT_SCRIPT_CONTENTS]", "") } else { out.replace("[COMPONENT_SCRIPT_CONTENTS]", &script.body) };
    type_markers(&out, ts)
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
