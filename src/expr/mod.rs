//! IR biểu thức của Saola (IR-0): cây biểu thức dựng thẳng từ cú pháp nguồn kiểu JS/TS của `.sao`.
//! Xem `docs/SAOLA_IR_SPEC_2026-12-02.md` §3. Đây thay cho vòng "đổi sang PHP rồi dịch ngược bằng regex".
//!
//! Phạm vi IR-0: lexer + parser + in lại dạng chuẩn + thống kê trên corpus thật.
//! Chưa có suy kiểu, tra helper, hay emitter (IR-1).

mod ast;
mod lexer;
pub(crate) mod lower_js;
mod parser;
mod printer;
pub(crate) mod shortcuts;

pub use ast::*;

thread_local! {
    static JINJA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Bật phương ngữ biểu thức Jinja cho các lần `parse_expr` trong phạm vi của guard (theo luồng hiện tại).
/// Phương ngữ là TẬP CHA của cú pháp Saola: thêm `== !=`, `and or not`, `in`/`not in`, `~`, `//`, `**`, `a if c else b`, `none/True/False/None`.
pub fn jinja_dialect(on: bool) -> JinjaGuard {
    JinjaGuard(JINJA.with(|j| j.replace(on)))
}

pub struct JinjaGuard(bool);

impl Drop for JinjaGuard {
    fn drop(&mut self) {
        JINJA.with(|j| j.set(self.0));
    }
}

pub(crate) fn is_jinja() -> bool {
    JINJA.with(|j| j.get())
}
pub use parser::{parse_expr, parse_foreach_head, parse_handler, parse_handler_items, ParseError, ParseErrorKind};
pub use lower_js::{lower, LowerCtx};
pub use printer::{print, print_with_json_keys};

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(src: &str) -> String {
        print(&parse_expr(src).unwrap_or_else(|e| panic!("{src}: {e}")))
    }

    fn jr(src: &str) -> String {
        let _g = jinja_dialect(true);
        print(&parse_expr(src).unwrap_or_else(|e| panic!("{src}: {e}")))
    }

    #[test]
    fn jinja_dialect_operators() {
        assert_eq!(jr("a == b and not c"), "a === b && !c");
        assert_eq!(jr("a != b or c"), "a !== b || c");
        assert_eq!(jr("x in [1, 2]"), "x in [1, 2]");
        assert_eq!(jr("x not in y"), "x not in y");
        assert_eq!(jr("'a' ~ b ~ 'c'"), "'a' ~ b ~ 'c'");
        assert_eq!(jr("7 // 2 + 1"), "7 // 2 + 1");
        assert_eq!(jr("2 ** 3 ** 2"), "2 ** 3 ** 2");
        assert_eq!(jr("(2 ** 3) ** 2"), "(2 ** 3) ** 2");
        assert_eq!(jr("-2 ** 2"), "-(2 ** 2)");
        assert_eq!(jr("a if c else b"), "c ? a : b");
        assert_eq!(jr("a if c else b if d else e"), "c ? a : d ? b : e");
        assert_eq!(jr("none"), "null");
        assert_eq!(jr("True and False"), "true && false");
        // `not` lỏng hơn so sánh: `not a == b` là `not (a == b)`
        assert_eq!(jr("not a == b"), "!(a === b)");
        // ngoài phương ngữ Jinja các dạng này vẫn bị từ chối
        for bad in ["a and b", "a ~ b", "a // b", "a if c else b", "none"] {
            let r = parse_expr(bad);
            assert!(r.is_err() || bad == "none", "{bad} phải bị từ chối ngoài Jinja");
        }
    }

    #[test]
    fn jinja_guard_restores_dialect() {
        {
            let _g = jinja_dialect(true);
            assert!(parse_expr("a == b").is_ok());
        }
        assert_eq!(print(&parse_expr("a == b").unwrap()), "a == b"); // ngoài Jinja: so sánh lỏng giữ nguyên
    }

    #[test]
    fn precedence_and_printing() {
        assert_eq!(rt("a+b*c"), "a + b * c");
        assert_eq!(rt("(a+b)*c"), "(a + b) * c");
        assert_eq!(rt("a-(b-c)"), "a - (b - c)");
        assert_eq!(rt("a&&b||c&&d"), "a && b || c && d");
        assert_eq!(rt("(a||b)&&c"), "(a || b) && c");
        assert_eq!(rt("!a&&b"), "!a && b");
        assert_eq!(rt("!(a&&b)"), "!(a && b)");
        assert_eq!(rt("a?b:c?d:e"), "a ? b : c ? d : e");
        assert_eq!(rt("(a?b:c)?d:e"), "(a ? b : c) ? d : e");
        // JS cấm trộn `??` với `||`/`&&` không ngoặc: bộ in luôn thêm ngoặc.
        assert_eq!(rt("a ?? b || c"), "a ?? (b || c)");
    }

    #[test]
    fn access_and_calls() {
        assert_eq!(rt("editor['initial']['items'] ?? []"), "editor['initial']['items'] ?? []");
        assert_eq!(rt("a?.b?.[0]?.(x)"), "a?.b?.[0]?.(x)");
        assert_eq!(rt("text(sprintf('k.%s', x))"), "text(sprintf('k.%s', x))");
        assert_eq!(rt("items.filter(x => x.ok).length"), "items.filter(x => x.ok).length");
        assert_eq!(rt("xs.map((a, b) => a + b)"), "xs.map((a, b) => a + b)");
    }

    #[test]
    fn literals() {
        assert_eq!(rt("\"it's\""), "'it\\'s'");
        assert_eq!(rt("1.50 + .5"), "1.50 + .5");
        assert_eq!(rt("`a ${x + 1} b`"), "`a ${x + 1} b`");
        assert_eq!(rt("`n: ${`i${j}`}`"), "`n: ${`i${j}`}`");
    }

    #[test]
    fn class_sets() {
        assert_eq!(rt("{'a', 'b': c && d, e}"), "{'a', 'b': c && d, e}");
        assert_eq!(rt("{[k]: v}"), "{[k]: v}");
    }

    #[test]
    fn rejects_outside_common_subset() {
        let kind = |s: &str| parse_expr(s).unwrap_err().kind;
        assert_eq!(kind("a = 1"), ParseErrorKind::Assign);
        assert_eq!(kind("[...a]"), ParseErrorKind::Spread);
        assert_eq!(kind("typeof a"), ParseErrorKind::Keyword);
        assert_eq!(parse_expr("a == b").unwrap(), parse_expr("a == b").unwrap());
        assert_eq!(print(&parse_expr("a == b && c != d").unwrap()), "a == b && c != d");
        assert_eq!(kind("$a"), ParseErrorKind::PhpVar);
        assert_eq!(kind("'a' . b"), ParseErrorKind::PhpConcat);
        assert_eq!(kind("a++"), ParseErrorKind::Update);
        assert_eq!(kind("a | upper"), ParseErrorKind::Pipe);
        assert_eq!(kind("x => { return 1 }"), ParseErrorKind::BlockArrow);
        assert_eq!(kind("a b"), ParseErrorKind::Trailing);
        assert_eq!(kind("'abc"), ParseErrorKind::Unterminated);
        assert_eq!(kind("a ?"), ParseErrorKind::Eof);
    }

    #[test]
    fn casts_and_php_arrays() {
        assert_eq!(rt("(event.target as HTMLInputElement).checked"), "(event.target as HTMLInputElement).checked");
        assert_eq!(rt("x as Foo.Bar[]"), "x as Foo.Bar[]");
        assert_eq!(parse_expr("['a' => 1, 2]").unwrap_err().kind, ParseErrorKind::PhpArray);
        assert_eq!(parse_expr("['a' => 1]").unwrap(), parse_expr("{'a': 1}").unwrap());
        assert_eq!(rt("$view.emit('a', $event)"), "$view.emit('a', $event)");
    }

    #[test]
    fn event_variable_is_allowed() {
        assert_eq!(rt("changeKind($event)"), "changeKind($event)");
    }

    #[test]
    fn handlers_and_foreach_heads() {
        assert_eq!(parse_handler("close()").unwrap().len(), 1);
        assert_eq!(print(&parse_handler("count += 1; save()").unwrap()[0]), "count = count + 1");
        assert!(parse_handler("a = 1").is_ok());
        let h = parse_foreach_head("vm['systemVars'] || [] as sys").unwrap();
        assert_eq!((h.key, h.item), (None, "sys".to_string()));
        assert_eq!(print(&h.source), "vm['systemVars'] || []");
        let h = parse_foreach_head("rows as k => v").unwrap();
        assert_eq!((h.key.as_deref(), h.item.as_str()), (Some("k"), "v"));
        assert_eq!(parse_foreach_head("xs as [a, b]").unwrap_err().kind, ParseErrorKind::Destructure);
    }

    #[test]
    fn vietnamese_identifiers_and_strings() {
        assert_eq!(rt("tên === 'Đức'"), "tên === 'Đức'");
    }
}
