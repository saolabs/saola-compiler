//! Handler sự kiện → danh sách phần tử của `events: { click: [ … ] }`, theo hợp đồng với `ViewController.invokeEventHandlers` (client):
//! mỗi mục là một HÀM `(event) => …` hoặc một DESCRIPTOR `{"handler": tên-method-của-view, "params": [ … ]}`. Tham số của descriptor
//! là hàm (tính LÚC BẤM: `p(event)`), chuỗi đặc biệt `"@EVENT"` (chính event) hoặc giá trị cố định (tính lúc gắn).
//!
//! Port có chọn lọc của `EventDirectiveProcessor.php`. Giữ đúng các dạng có chủ đích của tác giả; dạng mà PHP phát SAI thì
//! TỪ CHỐI (không sao chép):
//! - tham số là lời gọi có `event` bên trong bị PHP thay bằng `"@EVENT"` (mất lời gọi);
//! - lời gọi hàm lồng trong đối số của setter bị PHP đổi thành descriptor (`setN({"handler":"Number",…})`);
//! - nhiều lệnh ngăn bởi `;`; object/mảng/arrow làm tham số.

use super::ast::EventBinding;
use super::emit_js::{walk_idents, Emitter};
use super::parser::ViewError;
use crate::expr::Expr;
use crate::preprocessor::SymbolType;

type R<T> = Result<T, ViewError>;

const BUILTIN_CALLS: &[&str] = &["Number", "String", "Boolean", "parseInt", "parseFloat", "encodeURIComponent", "decodeURIComponent"];

/// Chế độ đối chiếu: `SAOC_STRICT_PHP=1` từ chối lại các dạng mà PHP phát SAI (cổng so PHP dùng để nhận ra "lệch vì PHP sai" thay vì lệch thật).
/// Mặc định Rust phát đầu ra đúng ngữ nghĩa.
pub(crate) fn strict_php() -> bool {
    std::env::var_os("SAOC_STRICT_PHP").is_some()
}

fn unsupported<T>(why: &str) -> R<T> {
    Err(ViewError::Unsupported(format!("handler: {why}")))
}

pub(super) fn mentions_event(e: &Expr) -> bool {
    let mut found = false;
    walk_idents(e, &mut |n| {
        if n == "event" || n == "$event" {
            found = true;
        }
    });
    found
}

fn contains_call(e: &Expr) -> bool {
    match e {
        Expr::Call { .. } => true,
        Expr::Member { obj, .. } => contains_call(obj),
        Expr::Index { obj, key, .. } => contains_call(obj) || contains_call(key),
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Paren(expr) => contains_call(expr),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => contains_call(left) || contains_call(right),
        Expr::Ternary { cond, then, otherwise } => contains_call(cond) || contains_call(then) || contains_call(otherwise),
        Expr::Array(xs) => xs.iter().any(contains_call),
        _ => false,
    }
}

/// Chuỗi truy cập thuần: `a.b`, `a['k']`, `a[i].b` (gốc là định danh, không gọi hàm, không literal đứng một mình).
fn is_access_chain(e: &Expr) -> bool {
    fn rooted(e: &Expr) -> bool {
        match e {
            Expr::Ident(_) => true,
            Expr::Member { obj, .. } => rooted(obj),
            Expr::Index { obj, key, .. } => rooted(obj) && (matches!(**key, Expr::Str(_) | Expr::Num(_)) || rooted(key)),
            _ => false,
        }
    }
    matches!(e, Expr::Member { .. } | Expr::Index { .. }) && rooted(e)
}

impl<'a> Emitter<'a> {
    /// Nhóm các mục theo tên sự kiện (giữ thứ tự xuất hiện): `click: [m1, m2], input: [m3]`.
    pub(super) fn events_js(&self, events: &[EventBinding]) -> R<String> {
        let mut by_name: Vec<(String, Vec<String>)> = Vec::new();
        for ev in &events.iter().collect::<Vec<_>>() {
            let mut items = Vec::new();
            for h in &ev.handler {
                items.push(self.handler_item(h)?);
            }
            match by_name.iter_mut().find(|(n, _)| *n == ev.name) {
                Some((_, hs)) => hs.extend(items),
                None => by_name.push((ev.name.clone(), items)),
            }
        }
        Ok(by_name.iter().map(|(n, hs)| format!("{n}: [{}]", hs.join(", "))).collect::<Vec<_>>().join(", "))
    }

    fn is_setter(&self, name: &str) -> bool {
        self.symbols.get(name).is_some_and(|s| s.ty == SymbolType::Setter)
    }

    fn is_state_name(&self, name: &str) -> bool {
        self.symbols.get(name).is_some_and(|s| s.ty == SymbolType::State)
    }

    /// Tên đưa vào descriptor. Client tìm nó trong method của view và bỏ qua tên lạ, nên hàm `import` được đánh dấu để bị từ chối.
    fn descriptor_name(&self, name: &str) -> String {
        let imported = self.symbols.get(name).is_some_and(|s| s.ty == SymbolType::Import);
        format!("{}{name}", if imported { crate::expr::lower_js::IMPORTED_CALL } else { "" })
    }

    /// Hàm bao ngoài của một mục handler dạng biểu thức: `(event) =>` nếu có tham chiếu `event`, không thì `() =>`.
    fn arrow_for(&self, e: &Expr, body: &str) -> String {
        if mentions_event(e) {
            format!("({}) => {body}", self.param("event"))
        } else {
            format!("() => {body}")
        }
    }

    fn handler_item(&self, e: &Expr) -> R<String> {
        match e {
            // `name(args)`
            Expr::Call { callee, args, optional: false } if matches!(&**callee, Expr::Ident(_)) => {
                let Expr::Ident(name) = &**callee else { unreachable!() };
                if self.is_state_name(name) {
                    return unsupported(&format!("`{name}(…)` gọi trực tiếp tên state (PHP coi là setter ngầm)"));
                }
                if self.is_setter(name) {
                    // SETTER của state: arrow, đối số tính lúc bấm. Lời gọi lồng nhau bằng tên trần bị PHP đổi thành descriptor.
                    for a in args {
                        if strict_php() && has_bare_call(a) {
                            return unsupported("lời gọi hàm lồng trong đối số của setter (PHP phát descriptor {handler, params} làm GIÁ TRỊ)");
                        }
                    }
                    let call = self.js_expr(e, true);
                    return Ok(format!("({}) => {call}", self.param("event")));
                }
                // `go('web.todos')`: client bỏ qua descriptor mang tên không phải method của view, nên phải là lời gọi thật
                if crate::expr::shortcuts::path(name).is_some() && self.symbols.get(name).is_none() && !self.listener_methods.contains(name) {
                    if strict_php() {
                        return unsupported(&format!("`{name}(…)` là hàm có sẵn (PHP phát descriptor mà client bỏ qua)"));
                    }
                    let body = arrow_body(&self.js_expr(e, true));
                    return Ok(self.arrow_for(e, &body));
                }
                // method của view: descriptor
                let mut params = Vec::new();
                for a in args {
                    params.push(self.descriptor_param(a)?);
                }
                Ok(format!("{{\"handler\":\"{}\",\"params\":[{}]}}", self.descriptor_name(name), params.join(",")))
            }
            // `name` trần: tham chiếu hàm, gọi với event
            Expr::Ident(name) => {
                if self.is_state_name(name) || self.is_setter(name) {
                    return unsupported(&format!("`{name}` trần (PHP hiểu là `setX(x)`)"));
                }
                Ok(format!("{{\"handler\":\"{}\"}}", self.descriptor_name(name)))
            }
            // gọi qua đối tượng / chuỗi tuỳ chọn / biểu thức: arrow
            Expr::Call { .. } => {
                let body = arrow_body(&self.js_expr(e, true));
                Ok(self.arrow_for(e, &body))
            }
            Expr::Assign { .. } => unsupported("phép gán (PHP đổi thành setter ngầm)"),
            Expr::Arrow { .. } => unsupported("arrow viết tay"),
            // biểu thức thuần ở mức trên cùng (`a ? f() : g()`, truy cập…): arrow, như nhánh cuối của PHP
            Expr::Ternary { .. } | Expr::Binary { .. } | Expr::Logical { .. } | Expr::Unary { .. } | Expr::Member { .. } | Expr::Index { .. } => {
                let body = arrow_body(&self.js_expr(e, true));
                Ok(self.arrow_for(e, &body))
            }
            _ => unsupported("dạng biểu thức chưa hỗ trợ"),
        }
    }

    /// Tham số của descriptor theo quy tắc của `processParameter` (PHP): quyết định theo HÌNH THỨC của văn bản tham số
    /// (chuỗi có `-`/dấu cách/`:`… cũng bị coi là "biểu thức" nên thành hàm — thói quen của PHP, tương đương về nghĩa, giữ để khớp byte),
    /// trừ các dạng PHP phát sai thì từ chối.
    fn descriptor_param(&self, e: &Expr) -> R<String> {
        if matches!(e, Expr::Ident(n) if n == "$event") {
            return Ok("\"@EVENT\"".into());
        }
        // `@computed`: PHP phát `() => tên` (định danh không tồn tại lúc chạy); đúng là hàm đọc `get$tên()` lúc bấm (view-divergent/computed-in-handler)
        if matches!(e, Expr::Ident(n) if self.symbols.get(n).is_some_and(|s| s.ty == SymbolType::Computed)) {
            return Ok(format!("() => {}", self.js_expr(e, true)));
        }
        // object literal: PHP coi là biểu thức (có `:`) nên thành hàm `(event) => ({…})`; chỉ khác kiểu viết khoá/nháy
        if matches!(e, Expr::Object(_)) {
            return Ok(format!("({}) => {}", self.param("event"), arrow_body(&self.js_expr(e, true))));
        }
        // mảng: PHP quyết định theo khoảng trắng trong CÁCH VIẾT của tác giả (`[1,2]` thô, `[1, 2]` thành hàm) — IR in dạng chuẩn nên không tái hiện được
        if matches!(e, Expr::Array(_) | Expr::Arrow { .. } | Expr::Assign { .. } | Expr::Template(_) | Expr::Cast { .. }) {
            if strict_php() {
                return unsupported("tham số là mảng/arrow/template (PHP quyết định theo cách viết của tác giả, chưa port)");
            }
            // đúng ngữ nghĩa: giá trị tính LÚC BẤM; arrow làm tham số được truyền như một hàm (client gọi `p(event)` nhận lại arrow đó)
            let body = arrow_body(&self.js_expr(e, true));
            return Ok(if matches!(e, Expr::Arrow { .. }) { format!("() => ({body})") } else { self.arrow_for(e, &body) });
        }
        // lời gọi hàm bằng TÊN TRẦN: `() => …` (hàm tính lúc bấm). Có `event` bên trong thì PHP thay bằng "@EVENT" (mất lời gọi): từ chối.
        if matches!(e, Expr::Call { callee, .. } if matches!(&**callee, Expr::Ident(_))) {
            if mentions_event(e) {
                if strict_php() {
                    return unsupported("tham số là lời gọi có `event` bên trong (PHP thay bằng \"@EVENT\", mất lời gọi)");
                }
                return Ok(format!("({}) => {}", self.param("event"), arrow_body(&self.js_expr(e, true))));
            }
            return Ok(format!("() => {}", arrow_body(&self.js_expr(e, true))));
        }
        if strict_php() && mentions_event(e) && contains_call(e) && !matches!(e, Expr::Call { .. }) {
            return unsupported("tham số có lời gọi và `event` trộn lẫn (PHP phát dạng khác nhau tuỳ vị trí)");
        }
        let text = self.js_expr(e, true);
        let ident = !text.is_empty() && text.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$') && text.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
        if ident {
            // định danh (kể cả true/false/null và `event` trần): hàm đọc giá trị lúc bấm
            return Ok(if text == "event" { format!("({}) => event", self.param("event")) } else { format!("() => {text}") });
        }
        if looks_like_expression(&text) || mentions_event(e) {
            return Ok(format!("({}) => {}", self.param("event"), arrow_body(&text)));
        }
        // chuỗi truy cập thuần (`items[0]`, `row.id`): PHP đưa vào dưới dạng GIÁ TRỊ lúc gắn nên lỗi thời nếu dữ liệu đổi mà phần tử không vẽ lại.
        // Quyết định của tác giả (02/12): tính LÚC BẤM, như định danh trần (`() => x`). Hằng (chuỗi/số) vẫn là giá trị cố định.
        if !self.legacy_access_params && is_access_chain(e) {
            return Ok(format!("() => {text}"));
        }
        Ok(text)
    }
}

/// `looksLikeExpression` của PHP, áp lên văn bản tham số.
fn looks_like_expression(text: &str) -> bool {
    let v = text.trim();
    if v.contains("=>") || v == "\"@EVENT\"" {
        return false;
    }
    let int_like = {
        let d = v.strip_prefix('-').unwrap_or(v);
        !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())
    };
    if int_like || matches!(v, "true" | "false" | "null") {
        return false;
    }
    (v.contains('(') && v.contains(')')) || v.contains(['+', '-', '*', '/', '%', '>', '<', '=', '!', '&', '|', '?', ':']) || v.contains(' ')
}

/// Thân arrow là object literal phải bọc ngoặc, nếu không JS hiểu thành khối lệnh.
fn arrow_body(body: &str) -> String {
    if body.trim_start().starts_with('{') { format!("({body})") } else { body.to_string() }
}

/// Có lời gọi hàm bằng TÊN TRẦN (không phải method/builtin) trong biểu thức.
fn has_bare_call(e: &Expr) -> bool {
    let mut found = false;
    visit_calls(e, &mut |callee| {
        if let Expr::Ident(n) = callee {
            if !BUILTIN_CALLS.contains(&n.as_str()) {
                found = true;
            }
        }
    });
    found
}

fn visit_calls(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    match e {
        Expr::Call { callee, args, .. } => {
            f(callee);
            visit_calls(callee, f);
            args.iter().for_each(|a| visit_calls(a, f));
        }
        Expr::Member { obj, .. } => visit_calls(obj, f),
        Expr::Index { obj, key, .. } => {
            visit_calls(obj, f);
            visit_calls(key, f);
        }
        Expr::Unary { expr, .. } | Expr::Cast { expr, .. } | Expr::Paren(expr) => visit_calls(expr, f),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            visit_calls(left, f);
            visit_calls(right, f);
        }
        Expr::Ternary { cond, then, otherwise } => {
            visit_calls(cond, f);
            visit_calls(then, f);
            visit_calls(otherwise, f);
        }
        Expr::Array(xs) => xs.iter().for_each(|x| visit_calls(x, f)),
        _ => {}
    }
}
