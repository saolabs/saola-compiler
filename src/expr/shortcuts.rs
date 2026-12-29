//! Tên gọi trần dùng được ở mọi chỗ của view (`{{ }}`, handler, `<script setup>`), mọi nền tảng: `href('web.todos')` là
//! `App.Router.href('web.todos')`. View tự khai báo hay `import` trùng tên thì tên của view thắng.
//! Tệp `.ts` nhập cùng các tên này từ `@saolabs/client` (`src/core/helpers/shortcuts.ts`): giữ hai danh sách bằng nhau.

const SHORTCUTS: &[(&str, [&str; 3])] = &[
    ("href", ["App", "Router", "href"]),
    ("go", ["App", "Router", "go"]),
    ("text", ["App", "Helper", "text"]),
    ("trans", ["App", "Helper", "trans"]),
];

pub(crate) fn path(name: &str) -> Option<&'static [&'static str; 3]> {
    SHORTCUTS.iter().find(|(n, _)| *n == name).map(|(_, p)| p)
}

pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    SHORTCUTS.iter().map(|(n, _)| *n)
}
