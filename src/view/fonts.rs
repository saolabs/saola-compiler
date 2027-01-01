//! Phông đóng gói trong app: các tệp TTF/OTF mà thư viện UI khai ở `fonts` của manifest. saola-kit chép chúng vào gói app
//! (`platforms/apple/fonts`; Android: assets của module thư viện), nên `font-family` nêu tên một họ ở đây thì thẻ HTML vẽ đúng họ đó.
//! Tên, độ đậm và chiều cao dòng đọc thẳng từ tệp phông, không khai lại ở đâu.
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
pub struct Face {
    pub file: String,
    pub postscript: String,
    pub weight: u16,
    pub italic: bool,
}

#[derive(Debug, PartialEq)]
pub struct FontFamily {
    pub name: String,
    pub faces: Vec<Face>,
    /// chiều cao dòng tự nhiên / cỡ chữ (bảng `hhea`, cả iOS lẫn Android dùng bảng này)
    pub line: f64,
}

impl FontFamily {
    /// Mặt chữ đứng gần 400 nhất; độ đậm và nghiêng khác thì SwiftUI tự tìm trong họ đã nạp.
    fn regular(&self) -> &Face {
        self.faces.iter().min_by_key(|f| (f.italic, f.weight.abs_diff(400))).expect("họ phông có ít nhất một tệp")
    }

    /// Phần đầu lời gọi trong mã sinh ra (`SaolaFonts.swift`/`SaolaFonts.kt` định nghĩa hàm).
    pub fn call(&self, kotlin: bool) -> String {
        if kotlin { format!("saolaFont({:?})", self.name) } else { format!(".bundled({:?}", self.regular().postscript) }
    }
}

/// Gom các tệp theo họ; tệp không đọc được thì bỏ qua (CSS nêu tên họ đó sẽ có cảnh báo như họ không đóng gói).
pub fn read(files: &[PathBuf]) -> Vec<Arc<FontFamily>> {
    let mut out: Vec<FontFamily> = Vec::new();
    for path in files {
        let Some((name, face, line)) = face(path) else { continue };
        match out.iter_mut().find(|f| f.name == name) {
            Some(family) => family.faces.push(face),
            None => out.push(FontFamily { name, faces: vec![face], line }),
        }
    }
    out.into_iter().map(Arc::new).collect()
}

/// (họ, mặt chữ, chiều cao dòng) của một tệp sfnt.
fn face(path: &Path) -> Option<(String, Face, f64)> {
    let d = std::fs::read(path).ok()?;
    let u16_at = |at: usize| Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?));
    let i16_at = |at: usize| u16_at(at).map(|v| f64::from(v as i16));
    let u32_at = |at: usize| Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize);
    let table = |tag: &[u8]| (0..usize::from(u16_at(4)?)).map(|i| 12 + 16 * i).find(|&r| d.get(r..r + 4) == Some(tag)).and_then(|r| u32_at(r + 8));

    let (hhea, os2, names) = (table(b"hhea")?, table(b"OS/2")?, table(b"name")?);
    let upem = f64::from(u16_at(table(b"head")? + 18)?);
    let line = (i16_at(hhea + 4)? - i16_at(hhea + 6)? + i16_at(hhea + 8)?) / upem;

    let strings = names + usize::from(u16_at(names + 4)?);
    // tên Unicode của Windows (UTF-16BE): mọi phông dùng được trên web đều có
    let name = |id: u16| {
        let rec = (0..usize::from(u16_at(names + 2)?)).map(|i| names + 6 + 12 * i).find(|&r| u16_at(r) == Some(3) && u16_at(r + 6) == Some(id))?;
        let at = strings + usize::from(u16_at(rec + 10)?);
        let units: Vec<u16> = d.get(at..at + usize::from(u16_at(rec + 8)?))?.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
        String::from_utf16(&units).ok()
    };
    let face = Face { file: path.file_name()?.to_str()?.to_string(), postscript: name(6)?, weight: u16_at(os2 + 4)?, italic: u16_at(os2 + 62)? & 1 == 1 };
    // 16 là họ đầy đủ; 1 tách riêng từng độ đậm ("Be Vietnam Pro SemiBold")
    let family = name(16).or_else(|| name(1))?;
    // các tên này được viết thẳng vào chuỗi Swift/Kotlin
    let plain = |s: &str| !s.contains(['"', '\\', '$']) && !s.chars().any(char::is_control);
    [&family, &face.file, &face.postscript].iter().all(|s| plain(s)).then_some((family, face, line))
}

/// `SaolaFonts.swift`: nạp tệp phông trong gói app và `Font.bundled(…)`.
pub fn swift_file(families: &[Arc<FontFamily>]) -> String {
    let files: Vec<String> = families.iter().flat_map(|f| &f.faces).map(|f| format!("            {:?},\n", f.file)).collect();
    format!(
        "// Sinh bởi rust-saoc từ phông của thư viện UI. Đừng sửa.
import CoreText
import SwiftUI

extension Font {{
    /// Nạp một lần, trước chữ đầu tiên dùng tới.
    private static let bundledFiles: Void = {{
        let files = [
{}        ]
        for file in files {{
            guard let url = Bundle.main.url(forResource: file, withExtension: nil, subdirectory: \"fonts\") ?? Bundle.main.url(forResource: file, withExtension: nil) else {{ continue }}
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }}
    }}()

    static func bundled(_ face: String, size: CGFloat, weight: Font.Weight = .regular) -> Font {{
        _ = bundledFiles
        return .custom(face, fixedSize: size).weight(weight)
    }}
}}
",
        files.concat()
    )
}

/// `SaolaFonts.kt`: `saolaFont("Tên họ")` từ assets của app.
pub fn kotlin_file(package: &str, families: &[Arc<FontFamily>]) -> String {
    let list: Vec<String> = families
        .iter()
        .map(|f| {
            let faces: Vec<String> = f.faces.iter().map(|x| format!("        Triple({:?}, {}, {}),\n", x.file, x.weight, x.italic)).collect();
            format!("    {:?} to listOf(\n{}    ),\n", f.name, faces.concat())
        })
        .collect();
    format!(
        "// Sinh bởi rust-saoc từ phông của thư viện UI. Đừng sửa.
package {package}

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight

private val files = mapOf(
{})
private val loaded = mutableMapOf<String, FontFamily>()

/** Họ phông đóng gói trong app; gói thiếu tệp thì dùng phông hệ thống. */
@Composable
fun saolaFont(name: String): FontFamily {{
    val assets = LocalContext.current.assets
    return loaded.getOrPut(name) {{
        val packed = assets.list(\"\").orEmpty()
        val fonts = files[name].orEmpty().filter {{ it.first in packed }}.map {{ (file, weight, italic) ->
            Font(file, assets, FontWeight(weight), if (italic) FontStyle.Italic else FontStyle.Normal)
        }}
        if (fonts.isEmpty()) FontFamily.Default else FontFamily(fonts)
    }}
}}
",
        list.concat()
    )
}
