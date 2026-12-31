//! `saola`: the one command of a Saola project. It finds the project from the current folder and hands the arguments to the
//! tool that does the work: the project's `@saolabs/builder`, `rust-saoc`, or the app's own `saola:*` console commands.
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io};

const HELP: &str = "Saola

Usage: saola <command> [arguments]     (anywhere in the project)

  new <name>                    Create a Laravel for Rust app with saola-kit and a first screen
  check [path...]               Find syntax, DOM and type problems in .sao and .ts
  compile [context|all]         Compile views; --watch to keep going
  dist [context|all]            Static site, or the web part of a Tauri/Electron app
  web [context]                 Client bundle of one server-rendered context, in public/saola (saola build web runs it when needed)
  build [target]                Build web, ios, android, desktop...; in a PHP app, a context
  config <show|init|...>        Read or edit sao.config.json
  dev [context]                 Development server of a PHP app
  <anything else>               The app's own command: `saola add` runs `saola:add`

  saola <command> --help        Options of one command
  saola --version               Versions of saola, the builder and the compiler in use
";

const CHECK_HELP: &str = "Usage: saola check [path...] [--strict-portable] [--all] [--baseline=file] [--update-baseline]

Lints resources/saola (scripts, and the props of library components) and type-checks resources/saola/app and _common, or only the paths given.
--strict-portable makes web-only names in the lint an error; --baseline and --update-baseline handle known type errors (sao-check.baseline.json); --all lists them too.";

const NEW_HELP: &str = "Usage: saola new <name>

Runs `laravel new <name> --rust`, adds saola-kit, registers its provider in src/app.rs and runs `saola install`.";

const CONFIGURE: &str = "Application::configure()";
const PROVIDER: &str = "
        .with_providers(|providers| {
            providers.add(saola_kit::SaolaServiceProvider::new());
        })";

/// An exit code, or the reason nothing ran.
type Outcome<T = u8> = Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(reason) => {
            eprintln!("saola: {reason}");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Outcome {
    let Some((command, rest)) = args.split_first() else {
        println!("{HELP}");
        return Ok(0);
    };
    let cwd = env::current_dir().map_err(|e| format!("current folder: {e}"))?;
    let project = Project::around(&cwd);
    match (command.as_str(), rest) {
        ("help" | "--help" | "-h", _) => {
            println!("{HELP}");
            Ok(0)
        }
        ("--version" | "-v" | "-V", _) => project.version(),
        ("new", _) => new_app(rest),
        ("check", _) => project.check(rest, &cwd),
        ("compile", _) => hand_over(project.script("cli.js", rest)?),
        ("dist", _) => hand_over(project.script("dist-cli.js", rest)?),
        ("web", _) => hand_over(project.script("web.js", rest)?),
        // the builder's own `init` knows nothing of `serverViews` and `.env.production`
        ("config", [sub, tail @ ..]) if project.is_rust() && matches!(sub.as_str(), "init" | "show") => hand_over(project.cargo(&format!("config:{sub}"), tail)),
        ("config", _) => hand_over(project.script("config-cli.js", rest)?),
        (name, _) if project.is_rust() => hand_over(project.cargo(name, rest)),
        ("build", _) => hand_over(project.script("build-cli.js", rest)?),
        ("dev", _) => hand_over(project.script("dev-cli.js", rest)?),
        (name, _) if project.has("artisan") => {
            let mut php = project.command("php");
            php.args(["artisan", &format!("saola:{name}")]).args(rest);
            hand_over(php)
        }
        (name, _) => Err(format!("unknown command \"{name}\", and no app here to ask (no Cargo.toml or artisan). Run it inside a project; saola --help lists the commands")),
    }
}

struct Project {
    root: PathBuf,
}

impl Project {
    /// The nearest folder that is a Saola project; the current one when none is, for a library or an app without saola-kit yet.
    fn around(cwd: &Path) -> Self {
        let is_project = |dir: &&Path| {
            dir.join("sao.config.json").is_file()
                || dir.join("artisan").is_file()
                || fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|manifest| manifest.contains("saola-kit"))
        };
        Self { root: cwd.ancestors().find(is_project).unwrap_or(cwd).to_owned() }
    }

    fn has(&self, path: &str) -> bool {
        self.root.join(path).exists()
    }

    fn is_rust(&self) -> bool {
        self.has("Cargo.toml") && !self.has("artisan")
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.root);
        command
    }

    fn cargo(&self, name: &str, args: &[String]) -> Command {
        let mut cargo = self.command("cargo");
        cargo.args(["run", "--", &format!("saola:{name}")]).args(args);
        cargo
    }

    /// The folder and version of the builder this project pins, looked up like Node does.
    fn builder(&self) -> Option<(PathBuf, String)> {
        self.root.ancestors().map(|dir| dir.join("node_modules/@saolabs/builder")).find_map(|dir| {
            let package: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join("package.json")).ok()?).ok()?;
            Some((dir, package["version"].as_str().unwrap_or("?").to_owned()))
        })
    }

    fn script(&self, name: &str, args: &[String]) -> Outcome<Command> {
        let Some((dir, version)) = self.builder() else {
            let install = if self.is_rust() { "saola add web" } else { "npm install -D @saolabs/builder" };
            return Err(format!("this project has no @saolabs/builder (or `npm install` has not run): run `{install}`"));
        };
        let file = dir.join("src").join(name);
        if !file.is_file() {
            return Err(format!("this project's @saolabs/builder {version} is too old for this command: npm install -D @saolabs/builder@latest"));
        }
        let mut node = self.command("node");
        node.arg(file).args(args);
        Ok(node)
    }

    /// The `rust-saoc` of the project, or `None` when it compiles with PHP. The same order as `rust-compiler.js` in the builder and
    /// `find_compiler` in saola-kit, so every command uses one binary: change the three together.
    fn compiler(&self) -> Outcome<Option<PathBuf>> {
        let variable = |name| env::var_os(name).filter(|value| !value.is_empty());
        let chosen = variable("SAOLA_COMPILER");
        if variable("SAOLA_PHP_COMPILER").is_some() || self.has("vendor/bin/saoc") || self.has("vendor/saola/compiler/bin/saoc") {
            return Ok(None);
        }
        if let Some(path) = chosen {
            return Ok(Some(path.into()));
        }
        if !self.has("Cargo.toml") {
            return Ok(None);
        }
        let exe = format!("rust-saoc{}", env::consts::EXE_SUFFIX);
        let newest = ["../.cargo-target", "../../.cargo-target", "../saola-compiler/target", "../../saola-compiler/target", "target"]
            .iter()
            .flat_map(|dir| ["release", "debug"].map(|profile| self.root.join(dir).join(profile).join(&exe)))
            .filter_map(|file| Some((fs::metadata(&file).and_then(|meta| meta.modified()).ok()?, file)))
            .max_by_key(|(time, _)| *time);
        if let Some((_, file)) = newest {
            return Ok(Some(file));
        }
        // with the compiler's source beside the app, a `rust-saoc` on PATH is an older install: do not use it in silence
        let source = ["../saola-compiler", "../../saola-compiler"].map(|dir| self.root.join(dir)).into_iter().find(|dir| {
            fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|manifest| manifest.contains("name = \"saola-compiler\""))
        });
        match source {
            Some(dir) => Err(format!(
                "rust-saoc is not built from {} (the one on PATH may be older and is not used): run `cargo build --bin rust-saoc` there, or set SAOLA_COMPILER",
                dir.display()
            )),
            None => Ok(Some(exe.into())),
        }
    }

    /// Both checks always run, so one pass shows every problem. Each ignores the flags of the other.
    fn check(&self, args: &[String], cwd: &Path) -> Outcome {
        if args.iter().any(|arg| arg == "--help" || arg == "-h") {
            println!("{CHECK_HELP}");
            return Ok(0);
        }
        // paths are typed from the current folder, the tools run in the root
        let below = cwd.strip_prefix(&self.root).unwrap_or(Path::new(""));
        let is_flag = |arg: &String| arg.starts_with("--");
        let args: Vec<String> = args.iter().map(|arg| if is_flag(arg) { arg.clone() } else { below.join(arg).to_string_lossy().into_owned() }).collect();
        let named = !args.iter().all(is_flag);
        if !named && !self.has("resources/saola") {
            return Err("nothing to check: no resources/saola here. Run it inside a Saola project, or name a folder".to_owned());
        }
        let compiler = self.compiler()?;
        let mut lint = 0;
        if let Some(compiler) = &compiler {
            let mut command = self.command(compiler);
            command.arg("lint").args((!named).then_some("resources/saola")).args(&args);
            lint = wait(command).map_err(|e| format!("{e}: run `cargo install saola-compiler`, or set SAOLA_COMPILER"))?;
        } else {
            println!("lint: skipped, this project does not compile with rust-saoc");
        }
        // Strict types are for code shared by every platform; a web-only project names the folders it wants checked.
        if !named && !["app", "_common", "_app"].iter().any(|dir| self.has(&format!("resources/saola/{dir}"))) {
            println!("types: skipped, no resources/saola/app or resources/saola/_common; name a folder to check it");
            return if compiler.is_some() { Ok(lint) } else { Err("nothing was checked".to_owned()) };
        }
        let types = wait(self.script("script-check.js", &args)?)?;
        Ok(if lint != 0 { lint } else { types })
    }

    fn version(&self) -> Outcome {
        println!("saola {}", env!("CARGO_PKG_VERSION"));
        if let Some((_, version)) = self.builder() {
            println!("@saolabs/builder {version}");
        }
        let Some(compiler) = self.compiler()? else { return Ok(0) };
        println!("compiler: {}", compiler.display());
        let mut command = self.command(compiler);
        command.arg("--version");
        wait(command)
    }
}

/// A new app: what `docs/getting-started.md` of saola-kit asks for by hand, up to the first screen.
fn new_app(args: &[String]) -> Outcome {
    let name = match args {
        [flag] if flag == "--help" || flag == "-h" => {
            println!("{NEW_HELP}");
            return Ok(0);
        }
        [name] if !name.starts_with('-') => name,
        _ => return Err(NEW_HELP.to_owned()),
    };
    let step = |dir: &str, program: &str, args: &[&str]| -> Outcome<()> {
        let shown = format!("{program} {}", args.join(" "));
        println!("> {shown}");
        let mut command = Command::new(program);
        command.current_dir(dir).args(args);
        match wait(command)? {
            0 => Ok(()),
            code => Err(format!("`{shown}` failed with exit code {code}")),
        }
    };
    step(".", "laravel", &["new", name, "--rust"]).map_err(|e| {
        if e.ends_with("not found") { format!("{e}: install the Laravel CLI, https://laravel.com/rust/docs") } else { e }
    })?;
    step(name, "cargo", &["add", "saola-kit", "--features", "page,tokens"])?;
    let file = Path::new(name).join("src/app.rs");
    let app = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if app.matches(CONFIGURE).count() != 1 {
        return Err(format!("{} has no `{CONFIGURE}` to register saola-kit after. Add `providers.add(saola_kit::SaolaServiceProvider::new())` there, then run `saola install`", file.display()));
    }
    fs::write(&file, app.replacen(CONFIGURE, &format!("{CONFIGURE}{PROVIDER}"), 1)).map_err(|e| format!("{}: {e}", file.display()))?;
    step(name, "cargo", &["run", "--", "saola:install"])?;
    println!("\nYour app is in {name}: `cd {name}` before the commands above.");
    Ok(0)
}

fn failed(command: &Command, error: &io::Error) -> String {
    let program = command.get_program().to_string_lossy();
    if error.kind() == io::ErrorKind::NotFound { format!("`{program}` not found") } else { format!("{program}: {error}") }
}

/// Runs a program in this terminal, to its exit code.
fn wait(mut command: Command) -> Outcome {
    let status = command.status().map_err(|e| failed(&command, &e))?;
    // no code: a signal ended it; a code above 255 exists only on Windows
    Ok(status.code().map_or(1, |code| u8::try_from(code).unwrap_or(1)))
}

/// Becomes the program, so signals (stopping `--watch`) and the exit code are its own.
#[cfg(unix)]
fn hand_over(mut command: Command) -> Outcome {
    let error = std::os::unix::process::CommandExt::exec(&mut command);
    Err(failed(&command, &error))
}

#[cfg(not(unix))]
fn hand_over(command: Command) -> Outcome {
    wait(command)
}
