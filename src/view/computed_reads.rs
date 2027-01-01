//! `<script setup>` đọc trần một `@computed` (`return shown.length`): runtime chỉ có `get$shown()`, tên trần không tồn tại.
//! Viết lại mọi lần đọc tên computed không bị che (tham số, biến cục bộ, hàm, catch… cùng tên) thành `get$tên()`, như template.
//! Gán vào computed là lỗi biên dịch (computed chỉ đọc). Hai lượt duyệt cùng thứ tự: lượt 1 gom tên khai báo theo phạm vi,
//! lượt 2 viết lại — nên tên khai báo sau chỗ dùng (hoisting) vẫn che đúng.
//!
//! `calls` dùng cùng cách duyệt cho tên gọi trần (`href(…)` → `App.Router.href(…)`, xem `expr::shortcuts`).
//! `function_reads` dùng nó để biết hàm script nào đọc state nào (khoá phản ứng của `{{ ham() }}`).

use std::collections::{BTreeSet, HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use oxc_syntax::scope::{ScopeFlags, ScopeId};

use crate::view::ViewError;

/// Viết lại một khối script; `computed` rỗng hoặc không nhắc tới tên nào thì trả nguyên văn.
pub fn rewrite(src: &str, computed: &[String]) -> Result<String, ViewError> {
    let names: HashSet<&str> = computed.iter().map(String::as_str).filter(|n| mentions(src, n)).collect();
    if names.is_empty() {
        return Ok(src.to_string());
    }
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    if let Some(e) = ret.diagnostics.first() {
        // Không phân tích được thì không biết chỗ nào là đọc computed: báo lỗi thay vì để tên trần (sai im lặng lúc chạy).
        return Err(ViewError::Structure(format!("<script setup> không phân tích được ({e}) nên không viết lại được chỗ đọc @computed")));
    }
    apply(src, &ret.program, &names, false)
}

/// Viết lại lời gọi các tên trong `names` (tên của `expr::shortcuts` mà view không tự khai báo).
pub fn calls(src: &str, names: &HashSet<&str>) -> Result<String, ViewError> {
    if !names.iter().any(|n| mentions(src, n)) {
        return Ok(src.to_string());
    }
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    // script sai cú pháp: bước biên dịch của từng đích báo lỗi, ở đây không có gì để viết lại
    if !ret.diagnostics.is_empty() {
        return Ok(src.to_string());
    }
    apply(src, &ret.program, names, true)
}

/// Khai báo cấp ngoài cùng của `<script setup>` → tên trong `state` mà nó đọc, kể cả qua hàm khác nó gọi.
/// Template gọi `visible()` thì phải vẽ lại khi các state này đổi, y như khi viết thẳng biểu thức. Script lỗi cú pháp → rỗng (bước khác báo).
pub fn function_reads(src: &str, state: &HashSet<&str>) -> HashMap<String, BTreeSet<String>> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    let mut tops: Vec<(String, Span)> = Vec::new();
    for s in &ret.program.body {
        match s {
            js::Statement::FunctionDeclaration(f) => tops.extend(f.id.iter().map(|id| (id.name.to_string(), f.span))),
            js::Statement::VariableDeclaration(v) => {
                for d in &v.declarations {
                    let mut b = Bound(Vec::new());
                    b.visit_binding_pattern(&d.id);
                    tops.extend(b.0.into_iter().map(|n| (n, d.span)));
                }
            }
            _ => {}
        }
    }
    let refs: Vec<Span> = walk_twice(&ret.program, state, false).edits.into_iter().map(|(s, _)| s).collect();
    let text = |s: Span| &src[s.start as usize..s.end as usize];
    let mut reads: HashMap<String, BTreeSet<String>> = tops
        .iter()
        .map(|(n, span)| (n.clone(), refs.iter().filter(|r| span.start <= r.start && r.end <= span.end).map(|r| text(*r).to_string()).collect()))
        .collect();
    let uses: Vec<(&str, &str)> = tops.iter().flat_map(|(n, span)| tops.iter().filter(move |(m, _)| m != n && mentions(text(*span), m)).map(move |(m, _)| (n.as_str(), m.as_str()))).collect();
    // hàm gọi hàm: lặp tới khi không thêm được nữa
    loop {
        let mut grew = false;
        for (n, m) in &uses {
            let more = reads[*m].clone();
            let own = reads.get_mut(*n).unwrap();
            let before = own.len();
            own.extend(more);
            grew |= own.len() > before;
        }
        if !grew {
            return reads;
        }
    }
}

/// Lượt 1 gom tên khai báo theo phạm vi, lượt 2 tìm chỗ đọc.
fn walk_twice<'n>(program: &js::Program, names: &'n HashSet<&'n str>, calls: bool) -> Walker<'n> {
    let mut w = Walker { names, calls, collect: true, scopes: Vec::new(), stack: Vec::new(), next: 0, edits: Vec::new(), err: None };
    w.visit_program(program);
    (w.collect, w.next, w.stack) = (false, 0, Vec::new());
    w.visit_program(program);
    w
}

fn apply(src: &str, program: &js::Program, names: &HashSet<&str>, calls: bool) -> Result<String, ViewError> {
    let mut w = walk_twice(program, names, calls);
    if let Some(e) = w.err {
        return Err(ViewError::Structure(e));
    }
    let mut out = src.to_string();
    w.edits.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
    for (span, text) in w.edits {
        out.replace_range(span.start as usize..span.end as usize, &text);
    }
    Ok(out)
}

pub fn mentions(src: &str, name: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    src.match_indices(name).any(|(i, _)| {
        !src[..i].chars().next_back().is_some_and(ident) && !src[i + name.len()..].chars().next().is_some_and(ident)
    })
}

struct Walker<'n> {
    names: &'n HashSet<&'n str>,
    /// `names` là tên gọi trần (chỉ viết lại lời gọi) chứ không phải computed
    calls: bool,
    /// lượt 1 (gom khai báo) hay lượt 2 (viết lại)
    collect: bool,
    /// tên khai báo của từng phạm vi, theo thứ tự gặp
    scopes: Vec<(ScopeFlags, HashSet<String>)>,
    /// chỉ số các phạm vi đang mở
    stack: Vec<usize>,
    next: usize,
    edits: Vec<(Span, String)>,
    err: Option<String>,
}

impl Walker<'_> {
    fn declare(&mut self, name: &str, var: bool) {
        if !self.collect || !self.names.contains(name) {
            return;
        }
        let at = if var { self.stack.iter().rev().find(|&&i| self.scopes[i].0.is_var()) } else { self.stack.last() };
        if let Some(&i) = at {
            self.scopes[i].1.insert(name.to_string());
        }
    }

    /// Tên computed cần viết lại: đúng tên và không phạm vi nào đang mở khai báo trùng.
    fn target(&self, name: &str) -> bool {
        !self.collect && self.names.contains(name) && !self.stack.iter().any(|&i| self.scopes[i].1.contains(name))
    }

    fn readonly(&mut self, name: &str) {
        if self.calls {
            return self.not_a_value(name);
        }
        self.err.get_or_insert_with(|| format!("<script setup> gán vào @computed `{name}`: computed chỉ đọc, hãy đổi state mà nó phụ thuộc"));
    }
}

impl Walker<'_> {
    /// `App.Router.href` tách khỏi `App.Router` thì mất `this`: báo lúc biên dịch thay vì hỏng lúc chạy.
    fn not_a_value(&mut self, name: &str) {
        self.err.get_or_insert_with(|| format!("<script setup> dùng `{name}` như một biến: đây là hàm có sẵn, chỉ gọi trực tiếp `{name}(…)`. Cần truyền hàm thì viết `(x) => {name}(x)`; cần biến riêng thì khai báo nó"));
    }
}

/// Tên mà một mẫu binding (`x`, `{ a: x }`, `[x, ...y]`) khai báo.
struct Bound(Vec<String>);
impl<'a> Visit<'a> for Bound {
    fn visit_binding_identifier(&mut self, it: &js::BindingIdentifier<'a>) {
        self.0.push(it.name.to_string());
    }
    fn visit_expression(&mut self, _: &js::Expression<'a>) {}
}

impl<'a> Visit<'a> for Walker<'_> {
    fn enter_scope(&mut self, flags: ScopeFlags, _: &std::cell::Cell<Option<ScopeId>>) {
        if self.collect {
            self.scopes.push((flags, HashSet::new()));
        }
        self.stack.push(self.next);
        self.next += 1;
    }

    fn leave_scope(&mut self) {
        self.stack.pop();
    }

    fn visit_binding_identifier(&mut self, it: &js::BindingIdentifier<'a>) {
        self.declare(&it.name, false);
    }

    fn visit_function(&mut self, it: &js::Function<'a>, flags: ScopeFlags) {
        // `function f() {}` khai báo `f` ở phạm vi bao ngoài; walk chỉ ghi nó vào phạm vi của chính hàm
        if let (true, Some(id)) = (it.is_declaration(), &it.id) {
            self.declare(&id.name, false);
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_variable_declaration(&mut self, it: &js::VariableDeclaration<'a>) {
        if it.kind == js::VariableDeclarationKind::Var {
            for d in &it.declarations {
                let mut b = Bound(Vec::new());
                b.visit_binding_pattern(&d.id);
                for n in b.0 {
                    self.declare(&n, true);
                }
            }
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_call_expression(&mut self, it: &js::CallExpression<'a>) {
        if let (true, js::Expression::Identifier(id)) = (self.calls, &it.callee)
            && self.target(&id.name)
            && let Some(path) = crate::expr::shortcuts::path(&id.name)
        {
            self.edits.push((id.span, path.join(".")));
            return self.visit_arguments(&it.arguments);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &js::IdentifierReference<'a>) {
        if self.target(&it.name) {
            if self.calls {
                return self.not_a_value(&it.name);
            }
            self.edits.push((it.span, format!("get${}()", it.name)));
        }
    }

    fn visit_object_property(&mut self, it: &js::ObjectProperty<'a>) {
        if let (true, js::Expression::Identifier(id)) = (it.shorthand, &it.value) {
            if !self.calls && self.target(&id.name) {
                self.edits.push((it.span(), format!("{0}: get${0}()", id.name)));
                return;
            }
        }
        walk::walk_object_property(self, it);
    }

    fn visit_simple_assignment_target(&mut self, it: &js::SimpleAssignmentTarget<'a>) {
        if let js::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = it {
            if self.target(&id.name) {
                return self.readonly(&id.name);
            }
        }
        walk::walk_simple_assignment_target(self, it);
    }

    fn visit_assignment_target_property_identifier(&mut self, it: &js::AssignmentTargetPropertyIdentifier<'a>) {
        if self.target(&it.binding.name) {
            return self.readonly(&it.binding.name);
        }
        walk::walk_assignment_target_property_identifier(self, it);
    }

    // Kiểu TS không phải chỗ đọc giá trị; bỏ cả hai lượt nên đếm phạm vi vẫn khớp.
    fn visit_ts_type(&mut self, _: &js::TSType<'a>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rw(src: &str) -> String {
        rewrite(src, &["shown".to_string()]).unwrap()
    }

    #[test]
    fn bare_read_becomes_getter_call() {
        assert_eq!(rw("function total() { return shown.length }"), "function total() { return get$shown().length }");
        assert_eq!(rw("const f = () => `${shown[0]}` + x.shown"), "const f = () => `${get$shown()[0]}` + x.shown");
    }

    #[test]
    fn shadowed_names_stay() {
        let src = "function a(shown: number) { return shown * 2 }\nfunction b() { const f = (shown) => shown; return f(1) }\nfunction c() { try {} catch (shown) { return shown } }\nfunction d() { if (1) { return shown } var shown = 1 }\nfunction e() { return shown }";
        let out = rw(src);
        assert_eq!(out.matches("get$shown()").count(), 1, "{out}");
        assert!(out.ends_with("function e() { return get$shown() }"), "{out}");
        // let trong khối con không che chỗ đọc ở ngoài khối
        assert_eq!(rw("function g() { { let shown = 1 } return shown }"), "function g() { { let shown = 1 } return get$shown() }");
        // khai báo cấp ngoài cùng của script che cho cả script
        assert_eq!(rw("const shown = 1\nfunction h() { return shown }"), "const shown = 1\nfunction h() { return shown }");
    }

    #[test]
    fn functions_report_the_state_they_read() {
        let src = "function visible(): Row[] { return rows.filter((r: Row) => r.kind === kind) }\nconst first = () => visible()[0]\nfunction title() { return label(first()) }\nfunction label(rows: Row) { return rows.kind }\nfunction note() { return { kind } }\nasync function save() { setKind('a') }";
        let reads = function_reads(src, &HashSet::from(["rows", "kind", "busy"]));
        let of = |n: &str| reads[n].iter().cloned().collect::<Vec<_>>().join(",");
        assert_eq!((of("visible"), of("first"), of("title")), ("kind,rows".into(), "kind,rows".into(), "kind,rows".into()));
        // tham số trùng tên state và `.kind` không phải đọc state; `{ kind }` thì phải
        assert_eq!((of("label"), of("note"), of("save")), (String::new(), "kind".into(), String::new()));
    }

    #[test]
    fn shorthand_property_keeps_key() {
        assert_eq!(rw("function o() { return { shown, shown: 1 } }"), "function o() { return { shown: get$shown(), shown: 1 } }");
    }

    #[test]
    fn shortcut_calls_become_app_calls() {
        let names: HashSet<&str> = crate::expr::shortcuts::names().collect();
        let rw = |src: &str| calls(src, &names).unwrap();
        assert_eq!(
            rw("async function f() { const r = await App.Http.get(href('a', { id: href('b') })); go('c'); return text(trans('k'), {}, x.text) }"),
            "async function f() { const r = await App.Http.get(App.Router.href('a', { id: App.Router.href('b') })); App.Router.go('c'); return App.Helper.text(App.Helper.trans('k'), {}, x.text) }"
        );
        // tên riêng của view, tham số và biến cục bộ thắng; `.text`, khoá object, kiểu và chuỗi không phải lời gọi
        for keep in [
            "function go(n: string) { App.Router.go(n) }\nfunction f() { go('x') }",
            "import { text } from './t'\nfunction f() { return text('x') }",
            "function f(text: string) { return text.trim() }",
            "function f(o: { text: string }) { return [o.text, o.href(1), { text: 1 }, 'go(1)'] } // text('x')",
        ] {
            assert_eq!(rw(keep), keep);
        }
        assert_eq!(rw("function f() { { const go = 1 } go('x') }"), "function f() { { const go = 1 } App.Router.go('x') }");
        for bad in ["const f = href", "xs.map(text)", "const o = { href }", "function f() { text = 'a' }"] {
            assert!(calls(bad, &names).unwrap_err().to_string().contains("chỉ gọi trực tiếp"), "{bad}");
        }
    }

    #[test]
    fn types_are_untouched_and_writes_are_errors() {
        assert_eq!(rw("function t(x: { shown: number }): void { console.log(shown) }"), "function t(x: { shown: number }): void { console.log(get$shown()) }");
        assert!(rewrite("function w() { shown = [] }", &["shown".into()]).is_err());
        assert!(rewrite("function w() { ({ shown } = o) }", &["shown".into()]).is_err());
        assert_eq!(rw("function n() { return 1 }"), "function n() { return 1 }");
    }
}
