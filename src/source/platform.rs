//! Phần dành riêng cho một nền tảng trong tệp `.sao`: `<script ios setup>`, `<script setup="ios,android">`, `<style macos>`,
//! `@only('ios') … @endonly`, `@iosonly … @endiosonly`, `<ios> … </ios>`. Lọc trên văn bản, trước mọi bước khác: phần của nền tảng
//! đang build được giữ (bỏ dấu bao), phần còn lại bị cắt, nên các bước sau chỉ thấy cú pháp `.sao` thường. Tiện ích VS Code và
//! `saola check` dùng bản TypeScript của tệp này (saola-language-support `src/platform.ts`): sửa một bên thì sửa cả hai.

use crate::error::CompileError;
use crate::rx;
use crate::support::php;
use std::borrow::Cow;
use std::ops::Range;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Platform {
    /// Trang chạy trong trình duyệt. App đóng gói, kể cả bằng Tauri/Electron, tính theo hệ điều hành của nó.
    #[default]
    Web,
    Ios,
    Android,
    Macos,
    Linux,
    Windows,
}

impl Platform {
    pub const ALL: [Platform; 6] = [Self::Web, Self::Ios, Self::Android, Self::Macos, Self::Linux, Self::Windows];

    pub fn name(self) -> &'static str {
        ["web", "ios", "android", "macos", "linux", "windows"][self as usize]
    }

    /// Không phân biệt hoa thường.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// `ios,android`, `'ios', 'android'`, `['ios', 'android']`.
    pub fn parse_list(text: &str) -> Result<Vec<Self>, String> {
        text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '\'' | '"' | '[' | ']'))
            .filter(|n| !n.is_empty())
            .map(|n| Self::parse(n).ok_or_else(|| format!("không có nền tảng `{n}` (nhận: {})", names(&Self::ALL))))
            .collect()
    }
}

/// `ios, android`
pub fn names(platforms: &[Platform]) -> String {
    platforms.iter().map(|p| p.name()).collect::<Vec<_>>().join(", ")
}

/// Tệp như thể viết riêng cho `platform`.
pub fn select(source: &str, platform: Platform) -> Result<Cow<'_, str>, CompileError> {
    Ok(without(source, cuts(source, platform)?, false))
}

/// Như `select` nhưng đoạn bị bỏ thành dấu cách (giữ xuống dòng): cùng độ dài, nên mọi vị trí vẫn là của tệp gốc.
pub fn mask(source: &str, platform: Platform) -> Result<Cow<'_, str>, CompileError> {
    Ok(without(source, cuts(source, platform)?, true))
}

/// Các bản khác nhau của một tệp (đã `mask`) và những nền tảng dùng từng bản; tệp không có phần riêng nào thì đúng một bản.
pub fn variants(source: &str) -> Result<Vec<(Vec<Platform>, Cow<'_, str>)>, CompileError> {
    let mut out: Vec<(Vec<Platform>, Cow<str>)> = Vec::new();
    for platform in Platform::ALL {
        let text = mask(source, platform)?;
        match out.iter_mut().find(|(_, t)| *t == text) {
            Some((platforms, _)) => platforms.push(platform),
            None => out.push((vec![platform], text)),
        }
    }
    Ok(out)
}

fn without(source: &str, cuts: Vec<Range<usize>>, masked: bool) -> Cow<'_, str> {
    if cuts.is_empty() {
        return Cow::Borrowed(source);
    }
    let (mut out, mut last) = (String::with_capacity(source.len()), 0);
    for cut in cuts {
        out.push_str(&source[last..cut.start]);
        if masked {
            out.extend(source[cut.clone()].bytes().map(|b| if matches!(b, b'\n' | b'\r') { b as char } else { ' ' }));
        }
        last = cut.end;
    }
    out.push_str(&source[last..]);
    Cow::Owned(out)
}

/// Khối đang mở: `range` là dấu mở, `close` là dấu đóng phải gặp.
struct Open {
    range: Range<usize>,
    close: String,
    keep: bool,
}

/// Các đoạn phải bỏ khi build cho `platform`, từ đầu tới cuối tệp. Phần của nền tảng khác vẫn được kiểm, nên viết sai thì bản build
/// nào cũng báo. Chú thích, `@verbatim`, `{{ }}` và thân `<script>`/`<style>` không được đọc như template.
fn cuts(source: &str, platform: Platform) -> Result<Vec<Range<usize>>, CompileError> {
    let b = source.as_bytes();
    let token = rx!(
        r"(?-u)(?i)\{\{--(?s:.)*?--\}\}|<!--(?s:.)*?-->|@verbatim\b(?s:.)*?@endverbatim\b|\{\{(?s:.)*?\}\}|\{!!(?s:.)*?!!\}|<(?P<raw>script|style)\b(?P<attrs>[^>]*)>|<(?P<wrapper>template|blade|sao:blade)\b(?P<unsupported>[^>]*)>|<(?P<end>/?)(?P<tag>web|ios|android|macos|linux|windows)(?P<tail>[\s/][^<>]*)?>|(?P<directive>@(?P<until>end)?(?P<only>web|ios|android|macos|linux|windows)?only)\b"
    );
    let error = |message: String, at: usize| CompileError::at(message, php::line_of(b, at));
    let mut cuts = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut from = 0;
    while let Some(found) = token.captures_at(b, from) {
        let whole = found.get(0).expect("cả đoạn khớp");
        let text = |group: &str| found.name(group).map(|m| &source[m.range()]);
        let mut mark = whole.range();
        from = mark.end;
        let kept = stack.last().is_none_or(|o| o.keep);

        if let Some(tag) = text("raw") {
            let tag = tag.to_ascii_lowercase();
            let (own, marks) = own_platforms(b, &tag, found.name("attrs").expect("cùng nhánh").range()).map_err(|e| error(e, mark.start))?;
            let close = if tag == "script" { rx!(r"(?-u)(?i)</script>") } else { rx!(r"(?-u)(?i)</style>") }.find_at(b, from);
            if let Some(close) = close {
                // lint coi dòng `@tên` trong script là khai báo, nên không bắt ở đây thì nó lọt thẳng vào JS
                if tag == "script" && let Some(inside) = rx!(r"(?-u)(?im)^[ \t]*@(?:end)?(?:web|ios|android|macos|linux|windows)?only\b").find(&b[from..close.start()]) {
                    return Err(error("trong `<script>` không dùng `@only`: đưa phần riêng ra một thẻ `<script ios setup> … </script>`".into(), from + inside.end()));
                }
                from = close.end();
            } else if !own.is_empty() {
                return Err(error(format!("`{}` chưa đóng bằng `</{tag}>`", &source[mark.clone()]), mark.start));
            }
            if kept && (own.is_empty() || own.contains(&platform)) {
                cuts.extend(marks);
            } else if kept {
                cuts.push(mark.start..from);
            }
            continue;
        }
        if let Some(wrapper) = text("wrapper") {
            if let Some(p) = attributes(b, found.name("unsupported").expect("cùng nhánh").range()).find_map(|a| Platform::parse(a.name)) {
                let p = p.name();
                return Err(error(format!("`<{wrapper} {p}>` không nhận tên nền tảng; bọc cả khối: `<{p}><{wrapper}>…</{wrapper}></{p}>`"), mark.start));
            }
            continue;
        }

        // (dấu đóng cần gặp, các nền tảng của khối; `None` = đây là dấu đóng)
        let (close, platforms) = if let Some(tag) = text("tag") {
            let name = tag.to_ascii_lowercase();
            let tail = text("tail").unwrap_or("").trim();
            if !matches!(tail, "" | "/") {
                // `a <ios && b> c` là phép so sánh, không phải thẻ
                if tail.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, ':' | '@' | '#')) {
                    return Err(error(format!("`<{tag}>` là thẻ nền tảng (bao phần chỉ dành cho {name}), không nhận thuộc tính; component thì đặt tên khác"), mark.start));
                }
                continue;
            }
            if tail == "/" {
                if kept {
                    cuts.push(mark); // `<ios/>`: không có nội dung
                }
                continue;
            }
            let own = Platform::parse(&name).map(|p| vec![p]);
            (format!("</{name}>"), own.filter(|_| text("end") == Some("")))
        } else if text("directive").is_some() {
            // `ten@iosonly.com` là email, `@@only` là chữ
            let before = b[..mark.start].last().copied().unwrap_or(b' ');
            let word = before.is_ascii_alphanumeric() || b"._+-".contains(&before);
            if before == b'@' || word && matches!(b[mark.end..], [b'.' | b'-', c, ..] if c.is_ascii_alphanumeric()) {
                continue;
            }
            let name = text("only").unwrap_or("").to_ascii_lowercase();
            let own = if text("until").is_some() {
                None
            } else if let Some(p) = Platform::parse(&name) {
                Some(vec![p])
            } else {
                // tên nền tảng không bao giờ chứa ngoặc
                let args = rx!(r"(?-u)^\s*\(([^()]*)\)").captures(&b[mark.end..]);
                let names = args.as_ref().and_then(|c| std::str::from_utf8(c.get(1)?.as_bytes()).ok()).unwrap_or("");
                let list = Platform::parse_list(names).map_err(|e| error(format!("@only: {e}"), mark.start))?;
                if list.is_empty() {
                    return Err(error("`@only` cần tên nền tảng, ví dụ `@only('ios', 'android') … @endonly`".into(), mark.start));
                }
                mark.end += args.map_or(0, |c| c[0].len());
                from = mark.end;
                Some(list)
            };
            (format!("@end{name}only"), own)
        } else {
            continue; // chú thích, `@verbatim`, `{{ }}`
        };

        if let Some(own) = platforms {
            let keep = kept && own.contains(&platform);
            if keep {
                cuts.push(mark.clone());
            }
            stack.push(Open { range: mark, close, keep });
            continue;
        }
        let Some(open) = stack.pop_if(|o| o.close == close) else {
            let why = match stack.last() {
                Some(o) => format!("khối `{}` mở ở dòng {} phải đóng bằng `{}` trước", &source[o.range.clone()], php::line_of(b, o.range.start), o.close),
                None => "không có dấu mở tương ứng".into(),
            };
            return Err(error(format!("`{}` thừa: {why}", &source[mark.clone()]), mark.start));
        };
        if open.keep {
            cuts.push(mark);
        } else if stack.last().is_none_or(|o| o.keep) {
            cuts.push(open.range.start..mark.end);
        }
    }
    match stack.pop() {
        Some(open) => Err(error(format!("`{}` chưa đóng bằng `{}`", &source[open.range.clone()], open.close), open.range.start)),
        None => Ok(cuts),
    }
}

struct Attribute<'a> {
    name: &'a str,
    /// Đã bỏ dấu nháy.
    value: Option<&'a str>,
    /// Kể cả khoảng trắng đứng trước.
    range: Range<usize>,
    name_end: usize,
}

fn attributes(b: &[u8], at: Range<usize>) -> impl Iterator<Item = Attribute<'_>> {
    let start = at.start;
    rx!(r#"(?-u)\s+([^\s=>"'/]+)(?:\s*=\s*("[^"]*"|'[^']*'|[^\s"'>]+))?"#).captures_iter(&b[at]).map(move |c| {
        let (whole, name) = (c.get(0).expect("cả đoạn khớp"), c.get(1).expect("nhóm 1"));
        let text = |m: regex::bytes::Match| std::str::from_utf8(&b[start + m.start()..start + m.end()]).unwrap_or("");
        Attribute {
            name: text(name),
            value: c.get(2).map(|v| text(v).trim_matches(['"', '\'']).trim()),
            range: start + whole.start()..start + whole.end(),
            name_end: start + name.end(),
        }
    })
}

/// Nền tảng ghi trên thẻ `<script …>`/`<style …>` (rỗng = mọi nền tảng), và các đoạn phải gỡ để bước sau thấy thẻ bình thường.
fn own_platforms(b: &[u8], tag: &str, at: Range<usize>) -> Result<(Vec<Platform>, Vec<Range<usize>>), String> {
    let (mut own, mut marks) = (Vec::new(), Vec::new());
    for attribute in attributes(b, at) {
        let Attribute { name, value, range, name_end } = attribute;
        if let Some(p) = Platform::parse(name) {
            if value.is_some_and(|v| !v.is_empty() && !v.eq_ignore_ascii_case("true") && !v.eq_ignore_ascii_case(name)) {
                return Err(format!("`{name}` trên `<{tag}>` không mang giá trị; viết `<{tag} {name}>`, hoặc bỏ hẳn nếu không dành cho {}", p.name()));
            }
            own.push(p);
            marks.push(range);
        } else if tag == "script" && name.eq_ignore_ascii_case("setup") {
            let list = Platform::parse_list(value.unwrap_or("")).map_err(|e| format!("`setup=\"{}\"`: {e}", value.unwrap_or("")))?;
            if !list.is_empty() {
                own.extend(list);
                marks.push(name_end..range.end);
            }
        }
    }
    Ok((own, marks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Platform::*;

    fn pick(source: &str, platform: Platform) -> String {
        select(source, platform).unwrap().into_owned()
    }

    fn fails(source: &str) -> String {
        // sai ở phần của nền tảng nào thì mọi bản build cũng phải báo
        let errors: Vec<String> = Platform::ALL.iter().map(|p| select(source, *p).unwrap_err().to_string()).collect();
        assert!(errors.iter().all(|e| *e == errors[0]), "{errors:?}");
        errors[0].clone()
    }

    #[test]
    fn a_script_names_its_platforms_as_attributes_or_in_setup() {
        for (source, plain, on) in [
            ("<script ios setup lang=\"ts\">a</script>", "<script setup lang=\"ts\">a</script>", vec![Ios]),
            ("<script setup IOS Android lang=\"ts\">a</script>", "<script setup lang=\"ts\">a</script>", vec![Ios, Android]),
            ("<script setup=\"ios\" lang=\"ts\">a</script>", "<script setup lang=\"ts\">a</script>", vec![Ios]),
            ("<script setup='Android, iOS'>a</script>", "<script setup>a</script>", vec![Ios, Android]),
            ("<script setup=windows>a</script>", "<script setup>a</script>", vec![Windows]),
            ("<script linux setup=\"macos\">a</script>", "<script setup>a</script>", vec![Linux, Macos]),
            ("<script web=\"\" src=\"/ios/a.js\" data-ios></script>", "<script src=\"/ios/a.js\" data-ios></script>", vec![Web]),
            ("<style scoped macos>a{}</style>", "<style scoped>a{}</style>", vec![Macos]),
            ("<script setup>a</script>", "<script setup>a</script>", Platform::ALL.to_vec()),
            ("<script setup=\"\">a</script>", "<script setup=\"\">a</script>", Platform::ALL.to_vec()),
        ] {
            for p in Platform::ALL {
                assert_eq!(pick(source, p), if on.contains(&p) { plain } else { "" }, "{source} trên {}", p.name());
            }
        }
    }

    #[test]
    fn blocks_keep_only_the_platform_being_built() {
        for (source, on) in [
            ("a@only('ios') b @endonly c", vec![Ios]),
            ("a@only( \"IOS\", 'android' ) b @endonly c", vec![Ios, Android]),
            ("a@only('ios, android') b @endonly c", vec![Ios, Android]),
            ("a@only(['ios','macos']) b @endonly c", vec![Ios, Macos]),
            ("a@only(web) b @endonly c", vec![Web]),
            ("a@iosonly b @endiosonly c", vec![Ios]),
            ("a@WindowsOnly b @endwindowsonly c", vec![Windows]),
            ("a<ios> b </ios> c", vec![Ios]),
            ("a<macOS > b </MacOS> c", vec![Macos]),
        ] {
            for p in Platform::ALL {
                assert_eq!(pick(source, p), if on.contains(&p) { "a b  c" } else { "a c" }, "{source} trên {}", p.name());
            }
        }
        let nested = "<ios>1@only('ios','android')2@endonly@androidonly 3@endandroidonly</ios>@only('ios','web')4<web>5</web>@endonly";
        assert_eq!(pick(nested, Ios), "124");
        assert_eq!(pick(nested, Android), "");
        assert_eq!(pick(nested, Web), "45");
        assert_eq!(pick("a<ios/>b", Ios), "ab");
    }

    #[test]
    fn blocks_may_hold_declarations_scripts_styles_and_templates() {
        let source = "@iosonly\n@props { a: number = 1 }\n@endiosonly\n<web><script setup>w</script></web>\n<ios><style>i{}</style><template><p/></template></ios>";
        assert_eq!(pick(source, Ios), "\n@props { a: number = 1 }\n\n\n<style>i{}</style><template><p/></template>");
        assert_eq!(pick(source, Web), "\n<script setup>w</script>\n");
        // trong thẻ và trong thuộc tính
        assert_eq!(pick("<p class=\"a@iosonly b@endiosonly\" @only('web')title=\"x\"@endonly>", Ios), "<p class=\"a b\" >");
    }

    #[test]
    fn text_that_only_looks_like_the_syntax_is_left_alone() {
        for source in [
            "{{-- <ios> @only('x') --}}",
            "<!-- </ios> @endonly -->",
            "@verbatim<ios>@endverbatim",
            "{{ '<ios>' }}{!! '@iosonly' !!}",
            "<script setup>const a = '<ios>@endonly';</script>",
            "<style>/* @only(x) <ios> */</style>",
            "me@iosonly.com",
            "@@only('ios')",
            "@readonly(a) @mobileonly",
            "@if(a <ios && b> c)x@endif",
            "<WebView src=\"a\"></WebView><Windowsill/><ios-badge></ios-badge>",
            "<template name=\"ios\"></template>",
        ] {
            for p in Platform::ALL {
                assert!(matches!(select(source, p), Ok(Cow::Borrowed(s)) if s == source), "{source}");
            }
        }
    }

    #[test]
    fn mistakes_are_errors_on_the_line_where_they_are() {
        for (source, message, line) in [
            ("\n<ios>\na", "`<ios>` chưa đóng bằng `</ios>`", 2),
            ("a\n@endonly", "`@endonly` thừa", 2),
            ("<ios>\n@endiosonly</ios>", "khối `<ios>` mở ở dòng 1 phải đóng bằng `</ios>` trước", 2),
            ("@only('ios')\n</ios>", "phải đóng bằng `@endonly` trước", 2),
            ("@only('iphone')x@endonly", "không có nền tảng `iphone`", 1),
            ("@only x @endonly", "`@only` cần tên nền tảng", 1),
            ("@only()x@endonly", "`@only` cần tên nền tảng", 1),
            ("<ios class=\"a\">x</ios>", "không nhận thuộc tính", 1),
            ("<script setup=\"iphone\">x</script>", "`setup=\"iphone\"`: không có nền tảng `iphone`", 1),
            ("<script ios=\"false\" setup>x</script>", "không mang giá trị", 1),
            ("<script ios setup>x", "chưa đóng bằng `</script>`", 1),
            ("<script setup>\n  @iosonly\n  f()\n  @endiosonly\n</script>", "trong `<script>` không dùng `@only`", 2),
            ("<template ios><p/></template>", "bọc cả khối", 1),
            ("<android>\n<ios>\n</android>", "phải đóng bằng `</ios>` trước", 3),
        ] {
            let e = fails(source);
            assert!(e.contains(message) && e.ends_with(&format!("[:{line}]")), "{source}: {e}");
        }
    }

    #[test]
    fn masking_keeps_every_position() {
        let source = "é<ios>ữ\nx</ios>\n<script ios setup>a</script><p>đ</p>";
        for p in Platform::ALL {
            let masked = mask(source, p).unwrap();
            assert_eq!(masked.len(), source.len());
            assert_eq!(masked.matches('\n').count(), source.matches('\n').count());
            assert_eq!(masked.find("<p>đ</p>"), source.find("<p>đ</p>"));
        }
        let found = variants(source).unwrap();
        assert_eq!(found.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), [vec![Web, Android, Macos, Linux, Windows], vec![Ios]]);
        assert_eq!(variants("<p/>").unwrap().len(), 1);
    }

    /// Bộ ca mẫu dùng chung với bản TypeScript (`test_platform.js` của saola-language-support đọc cùng tệp này).
    #[test]
    fn the_typescript_twin_agrees() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("../../tests/fixtures/platform-syntax.json")).unwrap();
        for case in &cases {
            let source = case["source"].as_str().unwrap();
            match variants(source) {
                Ok(versions) => {
                    let got: serde_json::Map<_, _> = versions
                        .iter()
                        .map(|(on, text)| (on.iter().map(|p| p.name()).collect::<Vec<_>>().join(","), text.as_ref().into()))
                        .collect();
                    assert_eq!(serde_json::Value::Object(got), case["versions"], "{source}");
                }
                Err(e) => assert_eq!((Some(e.message.as_str()), e.source_line), (case["error"].as_str(), case["line"].as_u64().map(|n| n as usize)), "{source}"),
            }
        }
    }
}
