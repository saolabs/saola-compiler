//! `saola` chọn đúng công cụ, chuyển đủ tham số và trả mã thoát. Các chương trình bên dưới là bản giả in ra tham số của mình.
#![cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs};

const BUILDER: &str = "node_modules/@saolabs/builder";
const APP_RS: &str = "Application::configure()\n        .with_migrations(migrations())";

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// `<sandbox>/app` với các tệp cho trước (`tên/` là thư mục), `<sandbox>/bin` là PATH.
fn project(files: &[&str]) -> Sandbox {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = env::temp_dir().join(format!("saola-cli-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::create_dir_all(dir.join("app")).unwrap();
    let sandbox = Sandbox(dir.canonicalize().unwrap());
    for file in files {
        write(&sandbox, &format!("app/{file}"), "");
    }
    for name in ["cargo", "php", "rust-saoc"] {
        program(&sandbox, name, &format!("echo \"{name} $*\"\nexit ${{EXIT_{}:-0}}", name.replace('-', "_").to_uppercase()));
    }
    program(&sandbox, "node", "script=$(basename \"$1\"); shift; echo \"$script $*\"; exit ${EXIT_NODE:-0}");
    program(&sandbox, "laravel", &format!("echo \"laravel $*\"; mkdir -p \"$2/src\"; echo '{APP_RS}' > \"$2/src/app.rs\"; exit ${{EXIT_LARAVEL:-0}}"));
    sandbox
}

fn write(sandbox: &Sandbox, path: &str, text: &str) {
    let file = sandbox.0.join(path);
    if path.ends_with('/') {
        return fs::create_dir_all(file).unwrap();
    }
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn program(sandbox: &Sandbox, name: &str, body: &str) {
    let path = format!("bin/{name}");
    write(sandbox, &path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(sandbox.0.join(path), fs::Permissions::from_mode(0o755)).unwrap();
}

fn builder(sandbox: &Sandbox, scripts: &[&str]) {
    write(sandbox, &format!("app/{BUILDER}/package.json"), "{ \"version\": \"1.2.3\" }");
    for script in scripts {
        write(sandbox, &format!("app/{BUILDER}/src/{script}"), "");
    }
}

#[derive(Debug, PartialEq)]
struct Output {
    code: i32,
    out: String,
    err: String,
}

fn saola_in(dir: &Path, sandbox: &Sandbox, args: &[&str], vars: &[(&str, &str)]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_saola"))
        .args(args)
        .current_dir(dir)
        .env("PATH", format!("{}:/usr/bin:/bin", sandbox.0.join("bin").display()))
        .env_remove("SAOLA_COMPILER")
        .env_remove("SAOLA_PHP_COMPILER")
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().trim().to_owned();
    Output { code: output.status.code().unwrap_or(-1), out: text(output.stdout), err: text(output.stderr) }
}

fn saola(sandbox: &Sandbox, args: &[&str], vars: &[(&str, &str)]) -> Output {
    saola_in(&sandbox.0.join("app"), sandbox, args, vars)
}

fn ok(out: &str) -> Output {
    Output { code: 0, out: out.to_owned(), err: String::new() }
}

#[test]
fn a_rust_app_has_builder_tools_and_its_own_commands() {
    let app = project(&["Cargo.toml"]);
    builder(&app, &["cli.js", "dist-cli.js", "web.js", "config-cli.js"]);
    for (args, out) in [
        (&["compile", "web", "--watch"][..], "cli.js web --watch"),
        (&["dist", "--app", "main:desktop"], "dist-cli.js --app main:desktop"),
        (&["web"], "web.js"),
        (&["config", "add-app", "admin"], "config-cli.js add-app admin"),
        (&["config", "init", "--force"], "cargo run -- saola:config:init --force"),
        (&["config", "show"], "cargo run -- saola:config:show"),
        (&["build", "main:ios", "--release"], "cargo run -- saola:build main:ios --release"),
        (&["add", "a b"], "cargo run -- saola:add a b"),
    ] {
        assert_eq!(saola(&app, args, &[]), ok(out));
    }
    assert_eq!(saola(&app, &["config:show"], &[("EXIT_CARGO", "7")]).code, 7);
    assert_eq!(saola(&app, &["compile"], &[("EXIT_NODE", "5")]).code, 5);
}

#[test]
fn a_php_app_builds_with_the_builder_and_asks_artisan_for_the_rest() {
    let app = project(&["artisan"]);
    builder(&app, &["build-cli.js", "dev-cli.js", "config-cli.js"]);
    assert_eq!(saola(&app, &["build", "web", "--minify"], &[]), ok("build-cli.js web --minify"));
    assert_eq!(saola(&app, &["dev"], &[]), ok("dev-cli.js"));
    assert_eq!(saola(&app, &["config", "show"], &[]), ok("config-cli.js show"));
    assert_eq!(saola(&app, &["theme:install", "aurora"], &[]), ok("php artisan saola:theme:install aurora"));
}

#[test]
fn it_works_from_any_folder_of_the_project() {
    let app = project(&["sao.config.json", "resources/saola/app/a.ts", "platforms/tauri/src-tauri/Cargo.toml"]);
    write(&app, "app/Cargo.toml", "[dependencies]\nsaola-kit = \"0.9\"\n");
    builder(&app, &["script-check.js"]);
    program(&app, "cargo", "pwd; echo \"cargo $*\"");
    let root = app.0.join("app");
    for dir in ["resources/saola", "platforms/tauri/src-tauri"] {
        assert_eq!(saola_in(&root.join(dir), &app, &["build"], &[]), ok(&format!("{}\ncargo run -- saola:build", root.display())));
    }
    let views = root.join("resources/saola");
    assert_eq!(saola_in(&views, &app, &["check", "app", "--all"], &[]), ok("rust-saoc lint resources/saola/app --all\nscript-check.js resources/saola/app --all"));
    assert_eq!(saola_in(&views, &app, &["check"], &[]), ok("rust-saoc lint resources/saola\nscript-check.js"));
}

#[test]
fn check_runs_both_tools_and_fails_when_either_does() {
    let app = project(&["Cargo.toml", "resources/saola/app/a.ts"]);
    builder(&app, &["script-check.js"]);
    let both = "rust-saoc lint resources/saola\nscript-check.js";
    for (vars, code) in [(&[][..], 0), (&[("EXIT_RUST_SAOC", "3")], 3), (&[("EXIT_NODE", "1")], 1)] {
        assert_eq!(saola(&app, &["check"], vars), Output { code, ..ok(both) });
    }
}

#[test]
fn check_says_what_it_skips_and_never_passes_when_it_checked_nothing() {
    let web = project(&["Cargo.toml", "resources/saola/web/a.ts"]);
    assert!(saola(&web, &["check"], &[]).out.starts_with("rust-saoc lint resources/saola\ntypes: skipped"));
    let php = project(&["artisan", "vendor/bin/saoc", "resources/saola/app/a.ts"]);
    builder(&php, &["script-check.js"]);
    let run = saola(&php, &["check"], &[]);
    assert!(run.out.starts_with("lint: skipped") && run.out.ends_with("\nscript-check.js"), "{run:?}");

    for (files, reason) in [
        (&[][..], "nothing to check: no resources/saola here"),
        (&["Cargo.toml"], "nothing to check: no resources/saola here"),
        (&["artisan", "resources/saola/web/a.ts"], "nothing was checked"),
    ] {
        let run = saola(&project(files), &["check"], &[]);
        assert!(run.code == 2 && run.err.contains(reason), "{run:?}");
    }
}

#[test]
fn the_newest_local_compiler_wins_and_an_unbuilt_source_is_named() {
    let app = project(&["Cargo.toml", "resources/saola/web/a.ts"]);
    write(&app, "saola-compiler/Cargo.toml", "name = \"saola-compiler\"");
    let run = saola(&app, &["check"], &[]);
    assert!(run.code == 2 && run.err.contains("rust-saoc is not built from"), "{run:?}");
    program(&app, "../.cargo-target/debug/rust-saoc", "echo local $*");
    assert!(saola(&app, &["check"], &[]).out.starts_with("local lint resources/saola\n"));
    let run = saola(&app, &["check"], &[("SAOLA_COMPILER", "/none/rust-saoc")]);
    assert!(run.code == 2 && run.err.contains("`/none/rust-saoc` not found: run `cargo install saola-compiler`"), "{run:?}");
}

#[test]
fn new_creates_the_app_registers_the_provider_and_installs() {
    let dir = project(&[]);
    let run = saola(&dir, &["new", "shop"], &[]);
    assert_eq!((run.code, run.err.as_str()), (0, ""));
    let ran: Vec<&str> = run.out.lines().filter(|line| line.starts_with("laravel ") || line.starts_with("cargo ")).collect();
    assert_eq!(ran, ["laravel new shop --rust", "cargo add saola-kit --features page,tokens", "cargo run -- saola:install"]);
    let app = fs::read_to_string(dir.0.join("app/shop/src/app.rs")).unwrap();
    assert!(app.starts_with("Application::configure()\n        .with_providers(|providers| {\n            providers.add(saola_kit::SaolaServiceProvider::new());\n        })\n        .with_migrations("), "{app}");

    let run = saola(&dir, &["new", "other"], &[("EXIT_LARAVEL", "1")]);
    assert!(run.code == 2 && !run.out.contains("cargo") && run.err.contains("`laravel new other --rust` failed"), "{run:?}");
    assert!(saola(&dir, &["new"], &[]).err.contains("Usage: saola new <name>"));
}

#[test]
fn mistakes_end_with_a_reason() {
    let empty = project(&[]);
    let run = saola(&empty, &["fly"], &[]);
    assert!(run.code == 2 && run.err.starts_with("saola: unknown command \"fly\""), "{run:?}");
    assert!(saola(&empty, &[], &[]).out.contains("Usage: saola <command>"));
    assert_eq!(saola(&empty, &["--version"], &[]), ok(&format!("saola {}", env!("CARGO_PKG_VERSION"))));

    let app = project(&["Cargo.toml"]);
    assert!(saola(&app, &["compile"], &[]).err.contains("no @saolabs/builder (or `npm install` has not run): run `saola add web`"));
    builder(&app, &["cli.js"]);
    assert!(saola(&app, &["web"], &[]).err.contains("builder 1.2.3 is too old"));
    assert_eq!(saola(&app, &["--version"], &[]).out, format!("saola {}\n@saolabs/builder 1.2.3\ncompiler: rust-saoc\nrust-saoc --version", env!("CARGO_PKG_VERSION")));
}
