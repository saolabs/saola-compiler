# saola-compiler

Compiler for Saola `.sao` views, written in Rust. One parse, several targets:

- **JS** — the client view class (`rust-saoc view-file X.sao`), hydration ids shared with the server output.
- **Jinja (SSR)** — a MiniJinja template that emits the hydration markers the Saola client claims (`rust-saoc view-ssr X.sao`).

```bash
cargo install saola-compiler      # installs the `rust-saoc` binary
rust-saoc view-file page.sao > page.js
rust-saoc view-ssr  page.sao > page.html
```

The Jinja output calls a fixed helper contract (`saola_compiler::view::SSR_HELPERS`: `text`, `trans`, `route`,
`truthy`, `empty`, `index_of`, `count`, `sprintf`, `json_encode`, `auth_user`, `site_*`, …); the server must register
them. [`saola-kit`](https://github.com/saolabs/saola-kit) does so for Laravel for Rust (`view` feature).

Views that call client-only code (script functions, JS builtins, app-specific helpers) are rejected with a clear
message instead of producing a template that fails at render time.

MIT licensed.
