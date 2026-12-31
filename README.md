# saola-compiler

Compiler for Saola `.sao` views, written in Rust. One parse, several targets:

- **JS** — the client view class (`rust-saoc view-file X.sao`), hydration ids shared with the server output.
- **Jinja (SSR)** — a MiniJinja template that emits the hydration markers the Saola client claims (`rust-saoc view-ssr X.sao`).
- **Blade** — the same SSR markers for Laravel PHP apps.
- **Native** — SwiftUI, Jetpack Compose or native desktop Rust for a whole app context (`rust-saoc native-build`), driven by `saola:build` in saola-kit.

```bash
cargo install saola-compiler      # installs `saola` and `rust-saoc`
saola --help                      # the command of a Saola project: new, check, compile, build, ...
rust-saoc view-file page.sao > page.js
rust-saoc view-ssr  page.sao > page.html
rust-saoc --version               # saola:build prints the compiler it uses
```

`saola` is what people type. It runs in any folder of a project and starts the tool that does the work: `@saolabs/builder` as pinned
by the project (`compile`, `dist`, `web`), `rust-saoc lint` and the type check (`check`), or the app's own console command
(`saola build` is `cargo run -- saola:build`). `rust-saoc` is the compiler those tools call.

`rust-saoc compile <file|-> --json [--view-path= --emit=js|blade|both --platform=web|ios|android|macos|linux|windows --view-format= --fn= --factory= --asset-prefix= --strict-urls]`

Luật URL: đường dẫn nội bộ viết cứng trong view (`href="/x"`, `navigate('/x')`) vào `warnings`; `--strict-urls` từ chối biên dịch (thoát 3). Dòng có `sao-allow-url` được miễn. Xem `docs/URL_AND_ROUTE_RULES.md`.
speaks the same contract as the PHP `saoc` (`{js, blade, css, imports, markers, warnings, lang}`), so
`@saolabs/builder` (`sao-dist`) can use it with no PHP: `<SAOLA_PHP_BINARY> <path> compile - --json …` — point
`SAOLA_PHP_BINARY` at a one-line wrapper that drops its first argument and execs `rust-saoc`. User directives
(`--directives`) and `--sandbox` are not supported yet (exit 2).

The Jinja output calls a fixed helper contract (`saola_compiler::view::SSR_HELPERS`: `text`, `trans`, `route`,
`truthy`, `empty`, `index_of`, `count`, `sprintf`, `json_encode`, `auth_user`, `site_*`, …); the server must register
them. [`saola-kit`](https://github.com/saolabs/saola-kit) does so for Laravel for Rust (`view` feature).

Views that call client-only code (script functions, JS builtins, app-specific helpers) are rejected with a clear
message instead of producing a template that fails at render time.

MIT licensed.
