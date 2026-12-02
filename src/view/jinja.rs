//! Mặt chữ Jinja của view (lát J1): hạ `{% … %}` / `{# … #}` / `{% raw %}` / điều khiển khoảng trắng `-` về các dòng directive
//! mà parser dòng đã hiểu (`@if/@elseif/@else/@endif`, `@foreach/@endforeach`). IR phía sau KHÔNG đổi: cùng `If`/`Foreach`, nên SSR, CSR và native dùng chung.
//!
//! Quy ước khoảng trắng: thẻ câu lệnh đứng RIÊNG một dòng hoạt động như dòng directive của Blade (thụt lề của dòng được giữ, xuống dòng của dòng bị bỏ) —
//! tương đương `trim_blocks`. Thẻ nằm giữa dòng chưa hỗ trợ (lát sau); dùng `{%-`/`-%}` để gộp.

use super::parser::ViewError;
use regex::Regex;

type R<T> = Result<T, ViewError>;

fn unsupported<T>(msg: impl Into<String>) -> R<T> {
    Err(ViewError::Unsupported(msg.into()))
}

/// `Some(văn bản đã hạ)` nếu có dấu hiệu Jinja (`{%`, `{#`, `{{-`, `-}}`), ngược lại `None`.
pub fn lower(template: &str) -> R<Option<String>> {
    // `{{-`/`-}}` là điều khiển khoảng trắng, còn `{{--`/`--}}` là comment Blade (không phải Jinja)
    let trim_open = Regex::new(r"\{[{%#]-[^-]").unwrap();
    let trim_close = Regex::new(r"[^-]-[%}#]\}").unwrap();
    if !template.contains("{%") && !template.contains("{#") && !trim_open.is_match(template) && !trim_close.is_match(template) {
        return Ok(None);
    }
    if template.contains("{%+") {
        return unsupported("`{%+` (tắt lstrip_blocks) của Jinja");
    }
    let t = escape_raw(template)?;
    // điều khiển khoảng trắng: `{%- … -%}`, `{{- … -}}`, `{#- … -#}` nuốt mọi khoảng trắng (cả xuống dòng) về phía có dấu `-`
    let t = Regex::new(r"\s*(\{[%{#])-([^-])").unwrap().replace_all(&t, "$1$2").into_owned();
    let t = Regex::new(r"([^-])-([%}#]\})\s*").unwrap().replace_all(&t, "$1$2").into_owned();
    let t = comments(&t)?;
    let tags = Regex::new(r"^\{%\s*([A-Za-z_]\w*)\s*(.*?)\s*%\}$").unwrap();
    let lines: Vec<&str> = t.split('\n').collect();
    let has_else = for_has_else(&lines, &tags);
    let mut out: Vec<String> = Vec::new();
    // khối đang mở: `Some(has_else)` là `for`, `None` là `if` (để `{% else %}` đi đúng chủ)
    let mut stack: Vec<Option<bool>> = Vec::new();
    let mut for_idx = 0usize;
    for line in lines {
        let stripped = line.trim();
        let indent = &line[..line.len() - line.trim_start().len()];
        let Some(c) = tags.captures(stripped) else {
            if stripped.contains("{%") {
                return unsupported("thẻ Jinja `{% … %}` nằm giữa dòng (đặt mỗi thẻ riêng một dòng, hoặc dùng `{%-`/`-%}` để gộp)");
            }
            out.push(line.to_string());
            continue;
        };
        let (name, rest) = (&c[1], c[2].trim());
        match name {
            "if" => {
                stack.push(None);
                out.push(format!("{indent}@if({rest})"));
            }
            "elif" => out.push(format!("{indent}@elseif({rest})")),
            "else" => {
                if stack.last() == Some(&Some(true)) {
                    out.push(format!("{indent}@endforeach"));
                    out.push("@else".to_string());
                } else {
                    out.push(format!("{indent}@else"));
                }
            }
            "endif" => {
                if stack.pop() != Some(None) {
                    return Err(ViewError::Structure("`{% endif %}` không khớp `{% if %}`".into()));
                }
                out.push(format!("{indent}@endif"));
            }
            "for" => {
                let source = rest.split_once(" in ").map(|(_, s)| s.trim()).ok_or_else(|| ViewError::Unsupported("`{% for %}` thiếu `in`".into()))?;
                let with_else = has_else.get(for_idx).copied().unwrap_or(false);
                for_idx += 1;
                stack.push(Some(with_else));
                if with_else {
                    out.push(format!("{indent}@if(({source}).length)"));
                    out.push(format!("@foreach({rest})"));
                } else {
                    out.push(format!("{indent}@foreach({rest})"));
                }
            }
            "endfor" => {
                let with_else = match stack.pop() {
                    Some(Some(w)) => w,
                    _ => return Err(ViewError::Structure("`{% endfor %}` không khớp `{% for %}`".into())),
                };
                out.push(if with_else { format!("{indent}@endif") } else { format!("{indent}@endforeach") });
            }
            other => return unsupported(format!("thẻ Jinja `{other}` (lát J2 trở đi)")),
        }
    }
    Ok(Some(out.join("\n")))
}

/// Với mỗi `{% for %}` (theo thứ tự xuất hiện): có `{% else %}` cùng cấp trước `{% endfor %}` không.
fn for_has_else(lines: &[&str], tags: &Regex) -> Vec<bool> {
    let mut result: Vec<bool> = Vec::new();
    let mut open: Vec<(usize, usize)> = Vec::new(); // (chỉ số trong result, độ sâu `if` bên trong)
    for l in lines {
        let Some(c) = tags.captures(l.trim()) else { continue };
        match &c[1] {
            "for" => {
                open.push((result.len(), 0));
                result.push(false);
            }
            "if" => {
                if let Some(top) = open.last_mut() {
                    top.1 += 1;
                }
            }
            "endif" => {
                if let Some(top) = open.last_mut() {
                    top.1 = top.1.saturating_sub(1);
                }
            }
            "else" => {
                if let Some((idx, 0)) = open.last().copied() {
                    result[idx] = true;
                }
            }
            "endfor" => {
                open.pop();
            }
            _ => {}
        }
    }
    result
}

/// `{% raw %}…{% endraw %}`: bỏ hai thẻ, và vô hiệu hoá mọi `{{`, `{%`, `{#` bên trong bằng thực thể (`&#123;`) — HTML vẫn là HTML, chỉ Jinja không được diễn giải.
fn escape_raw(t: &str) -> R<String> {
    // thẻ đứng riêng một dòng thì cả dòng biến mất (như thẻ câu lệnh khác); đứng giữa dòng thì chỉ bỏ thẻ
    let open = Regex::new(r"(?m)^[ \t]*\{%-?\s*raw\s*-?%\}[ \t]*\n?|\{%-?\s*raw\s*-?%\}").unwrap();
    let close = Regex::new(r"(?m)^[ \t]*\{%-?\s*endraw\s*-?%\}[ \t]*\n?|\{%-?\s*endraw\s*-?%\}").unwrap();
    let mut out = String::new();
    let mut rest = t;
    while let Some(o) = open.find(rest) {
        out.push_str(&rest[..o.start()]);
        let after = &rest[o.end()..];
        let Some(c) = close.find(after) else {
            return Err(ViewError::Structure("`{% raw %}` chưa có `{% endraw %}`".into()));
        };
        let body = &after[..c.start()];
        out.push_str(&Regex::new(r"\{([{%#!])").unwrap().replace_all(body, "&#123;$1"));
        rest = &after[c.end()..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `{# … #}` một dòng → `{{-- … --}}` (comment mà parser đã hiểu). Comment trải nhiều dòng chưa hỗ trợ.
fn comments(t: &str) -> R<String> {
    let re = Regex::new(r"\{#((?s:.*?))#\}").unwrap();
    let mut err = false;
    let out = re
        .replace_all(t, |c: &regex::Captures| {
            if c[1].contains('\n') || c[1].contains("--}}") {
                err = true;
            }
            format!("{{{{--{}--}}}}", &c[1])
        })
        .into_owned();
    if err {
        return unsupported("comment Jinja `{# #}` trải nhiều dòng hoặc chứa `--}}`");
    }
    if out.contains("{#") {
        return unsupported("`{#` chưa đóng");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::lower;

    fn l(t: &str) -> String {
        lower(t).unwrap().unwrap()
    }

    #[test]
    fn khong_co_dau_hieu_jinja_thi_khong_dung_vao() {
        assert_eq!(lower("<p>{{ a }}</p>\n@if(x)\n@endif").unwrap(), None);
    }

    #[test]
    fn if_elif_else_for() {
        assert_eq!(l("  {% if a %}\n  {% elif b %}\n  {% else %}\n  {% endif %}"), "  @if(a)\n  @elseif(b)\n  @else\n  @endif");
        assert_eq!(l("{% for x in xs %}\n{% endfor %}"), "@foreach(x in xs)\n@endforeach");
    }

    #[test]
    fn for_else_chi_gan_voi_for_gan_nhat_khong_voi_if_long_ben_trong() {
        let out = l("{% for x in xs %}\n{% if y %}\n{% else %}\n{% endif %}\n{% else %}\nE\n{% endfor %}");
        assert_eq!(out, "@if((xs).length)\n@foreach(x in xs)\n@if(y)\n@else\n@endif\n@endforeach\n@else\nE\n@endif");
    }

    #[test]
    fn raw_va_comment_va_trim() {
        assert_eq!(l("{% raw %}\n{{ a }}\n{% endraw %}"), "&#123;{ a }}\n");
        assert_eq!(l("a {# c #} b"), "a {{-- c --}} b");
        assert_eq!(l("<p>\n {{- a -}}\n</p>"), "<p>{{ a }}</p>");
    }

    #[test]
    fn tu_choi_dang_chua_ho_tro() {
        for bad in ["<p>{% if a %}x{% endif %}</p>", "{% set x = 1 %}", "{# a\nb #}", "{%+ if a %}", "{% raw %}x"] {
            assert!(lower(bad).is_err(), "{bad}");
        }
    }
}
