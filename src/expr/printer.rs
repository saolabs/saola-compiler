//! In IR về cú pháp nguồn chuẩn (JS-like, nháy đơn). Dùng để kiểm round-trip và hiển thị lỗi;
//! KHÔNG phải emitter JS (IR-1).

use super::ast::*;

fn prec(e: &Expr) -> u8 {
    match e {
        Expr::Assign { .. } | Expr::Arrow { .. } => 0,
        Expr::Cast { .. } => 6,
        Expr::Ternary { .. } => 1,
        Expr::Logical { op: LogicalOp::Nullish, .. } => 2,
        Expr::Logical { op: LogicalOp::Or, .. } => 3,
        Expr::Logical { op: LogicalOp::And, .. } => 4,
        Expr::Binary { op: BinaryOp::Eq | BinaryOp::Ne | BinaryOp::LooseEq | BinaryOp::LooseNe, .. } => 5,
        Expr::Binary { op: BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge | BinaryOp::In | BinaryOp::NotIn, .. } => 6,
        Expr::Binary { op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Concat, .. } => 7,
        Expr::Binary { .. } => 8,
        Expr::Unary { .. } => 9,
        _ => 10,
    }
}

pub fn print(e: &Expr) -> String {
    let mut s = String::new();
    write(&mut s, e);
    s
}

fn wrap(out: &mut String, e: &Expr, min: u8) {
    if prec(e) < min {
        out.push('(');
        write(out, e);
        out.push(')');
    } else {
        write(out, e);
    }
}

fn write(out: &mut String, e: &Expr) {
    match e {
        Expr::Null => out.push_str("null"),
        Expr::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Expr::Num(n) => out.push_str(n),
        Expr::Str(s) => write_str(out, s),
        Expr::Template(parts) => {
            out.push('`');
            for p in parts {
                match p {
                    TemplatePart::Text(t) => {
                        for c in t.chars() {
                            match c {
                                '`' => out.push_str("\\`"),
                                '\\' => out.push_str("\\\\"),
                                '$' => out.push_str("\\$"),
                                '\n' => out.push_str("\\n"),
                                other => out.push(other),
                            }
                        }
                    }
                    TemplatePart::Expr(x) => {
                        out.push_str("${");
                        write(out, x);
                        out.push('}');
                    }
                }
            }
            out.push('`');
        }
        Expr::Ident(n) => out.push_str(n),
        Expr::Member { obj, name, optional } => {
            wrap(out, obj, 10);
            out.push_str(if *optional { "?." } else { "." });
            out.push_str(name);
        }
        Expr::Index { obj, key, optional } => {
            wrap(out, obj, 10);
            out.push_str(if *optional { "?.[" } else { "[" });
            write(out, key);
            out.push(']');
        }
        Expr::Call { callee, args, optional } => {
            wrap(out, callee, 10);
            out.push_str(if *optional { "?.(" } else { "(" });
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write(out, a);
            }
            out.push(')');
        }
        Expr::Unary { op, expr } => {
            out.push(match op {
                UnaryOp::Not => '!',
                UnaryOp::Neg => '-',
                UnaryOp::Plus => '+',
            });
            // tránh `--x` / `++x` / `!!` vô tình đổi nghĩa: bọc toán hạng cũng là unary cùng dấu
            let same = matches!(&**expr, Expr::Unary { op: o, .. } if matches!((op, o), (UnaryOp::Neg, UnaryOp::Neg) | (UnaryOp::Plus, UnaryOp::Plus)));
            if same {
                out.push('(');
                write(out, expr);
                out.push(')');
            } else {
                wrap(out, expr, 9);
            }
        }
        // `**` kết hợp PHẢI và JS cấm toán hạng trái là phép đơn ngôi (`-2 ** 2` là lỗi cú pháp): luôn ngoặc nếu trái là `**` hoặc đơn ngôi
        Expr::Binary { op: BinaryOp::Pow, left, right } => {
            let p = prec(e);
            if matches!(&**left, Expr::Unary { .. }) {
                out.push('(');
                write(out, left);
                out.push(')');
            } else {
                wrap(out, left, p + 1);
            }
            out.push_str(" ** ");
            wrap(out, right, p);
        }
        Expr::Binary { op, left, right } => {
            let p = prec(e);
            wrap(out, left, p);
            out.push_str(match op {
                BinaryOp::Add => " + ",
                BinaryOp::Sub => " - ",
                BinaryOp::Mul => " * ",
                BinaryOp::Div => " / ",
                BinaryOp::Mod => " % ",
                BinaryOp::Lt => " < ",
                BinaryOp::Le => " <= ",
                BinaryOp::Gt => " > ",
                BinaryOp::Ge => " >= ",
                BinaryOp::Eq => " === ",
                BinaryOp::Ne => " !== ",
                BinaryOp::LooseEq => " == ",
                BinaryOp::LooseNe => " != ",
                BinaryOp::Concat => " ~ ",
                BinaryOp::FloorDiv => " // ",
                BinaryOp::Pow => " ** ",
                BinaryOp::In => " in ",
                BinaryOp::NotIn => " not in ",
            });
            wrap(out, right, p + 1);
        }
        Expr::Logical { op, left, right } => {
            let p = prec(e);
            let mixes = |child: &Expr| {
                matches!((op, child), (LogicalOp::Nullish, Expr::Logical { op: LogicalOp::Or | LogicalOp::And, .. })
                    | (LogicalOp::Or | LogicalOp::And, Expr::Logical { op: LogicalOp::Nullish, .. }))
            };
            if mixes(left) {
                out.push('(');
                write(out, left);
                out.push(')');
            } else {
                wrap(out, left, p);
            }
            out.push_str(match op {
                LogicalOp::And => " && ",
                LogicalOp::Or => " || ",
                LogicalOp::Nullish => " ?? ",
            });
            if mixes(right) {
                out.push('(');
                write(out, right);
                out.push(')');
            } else {
                wrap(out, right, p + 1);
            }
        }
        Expr::Ternary { cond, then, otherwise } => {
            wrap(out, cond, 2);
            out.push_str(" ? ");
            wrap(out, then, 1);
            out.push_str(" : ");
            wrap(out, otherwise, 1);
        }
        Expr::Array(items) => {
            out.push('[');
            for (i, a) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write(out, a);
            }
            out.push(']');
        }
        Expr::Object(entries) => {
            out.push('{');
            for (i, en) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                match en {
                    ObjectEntry::Flag(x) => wrap(out, x, 1),
                    ObjectEntry::Pair(k, v) => {
                        match k {
                            ObjectKey::Ident(n) | ObjectKey::Num(n) => out.push_str(n),
                            ObjectKey::Str(s) if DQ_KEYS.with(|c| c.get()) => {
                                out.push('"');
                                out.push_str(&s.replace('\\', "\\\\").replace('"', "\\\""));
                                out.push('"');
                            }
                            ObjectKey::Str(s) => write_str(out, s),
                            ObjectKey::Computed(x) => {
                                out.push('[');
                                write(out, x);
                                out.push(']');
                            }
                        }
                        out.push_str(": ");
                        wrap(out, v, 1);
                    }
                }
            }
            out.push('}');
        }
        Expr::Arrow { params, body } => {
            if params.len() == 1 {
                out.push_str(&params[0]);
            } else {
                out.push('(');
                out.push_str(&params.join(", "));
                out.push(')');
            }
            out.push_str(" => ");
            wrap(out, body, 1);
        }
        Expr::Block(items) => {
            out.push_str("{ ");
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str("; ");
                }
                wrap(out, x, 0);
            }
            out.push_str(" }");
        }
        Expr::Cast { expr, ty } => {
            wrap(out, expr, 6);
            out.push_str(" as ");
            out.push_str(ty);
        }
        Expr::Paren(inner) => {
            out.push('(');
            write(out, inner);
            out.push(')');
        }
        Expr::Assign { target, value } => {
            write(out, target);
            out.push_str(" = ");
            write(out, value);
        }
    }
}

thread_local! {
    static DQ_KEYS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// In biểu thức với khoá object là chuỗi nháy KÉP (`{"a": 1}`), như PHP dịch object literal của giá trị khai báo; chuỗi giá trị vẫn nháy đơn.
pub fn print_with_json_keys(e: &Expr) -> String {
    DQ_KEYS.with(|c| c.set(true));
    let s = print(e);
    DQ_KEYS.with(|c| c.set(false));
    s
}

fn write_str(out: &mut String, s: &str) {
    out.push('\'');
    for c in s.chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
}
