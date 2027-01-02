use anyhow::{Context, Result, bail};
use ayu::codegen;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ayu::cli::USAGE;

mod certificate;

/// The allocator of the host and the compiler (the program's own memory is
/// Wasm's): see Cargo.toml.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// `ayu build --exe`: the runner with the program appended (`src/exe.rs`).
///
/// The program is compiled ahead of time for the runner's target, which the
/// runner's binary names (`exe::RunnerInfo`), so the executable starts
/// without compiling. A runner from before that format gets the module in
/// the first format, and so does a runner with a compiler when its Wasmtime
/// or its target is not one this `ayu` compiles for.
/// Writes an executable as a new file beside `output`, then renames it over
/// `output`. Rewriting a binary in place keeps its inode, and macOS caches a
/// binary's code signature by inode: a program rebuilt over the old one was
/// at times killed as it started, with nothing printed.
fn write_new_file(output: &Path, bytes: &[u8]) -> Result<()> {
    let name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "exe".to_string());
    let new = output.with_file_name(format!(".{name}.{}.ayu-new", std::process::id()));
    let written = (|| -> Result<()> {
        std::fs::write(&new, bytes).with_context(|| format!("writing {}", new.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
                .with_context(|| format!("making {} executable", output.display()))?;
        }
        std::fs::rename(&new, output).with_context(|| format!("writing {}", output.display()))
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// Writes `wasm` as an executable: `runner` with the program's code after
/// it. `untraced` is the program built again without trace points, when `wasm`
/// has them: what greent's code is compiled from, since a run that traces
/// never goes to greent, and the trace points cost a call-heavy program a
/// quarter of its time though off.
fn build_exe(
    wasm: &[u8],
    untraced: Option<&[u8]>,
    runner: Option<PathBuf>,
    output: &Path,
    debug: bool,
) -> Result<()> {
    use ayu::exe::{self, Kind, Precompiled, RunnerInfo};
    let runner = match runner {
        Some(r) => r,
        None => default_runner()?,
    };
    let bytes = std::fs::read(&runner)
        .with_context(|| format!("reading the runner {}", runner.display()))?;
    let base = exe::base(&bytes);
    let this = RunnerInfo::this();
    // A program with `[net]` goes only to a runner that holds it to it
    // (SPEC §16, "Where the network goes").
    let net = ayu::peers::in_module(wasm)
        .map_err(|e| anyhow::anyhow!(e))?
        .is_some();
    if net && !RunnerInfo::find(base).is_some_and(|i| i.net) {
        bail!(
            "the runner {} is from before [net] in ayu.toml: it would run the program without \
             the limits on where it listens and connects; use a runner built from the same Ayu \
             as this ayu",
            runner.display()
        );
    }
    // And one with `[fs]` only to a runner that holds it to that (SPEC §12.5).
    let fs = ayu::dirs::in_module(wasm)
        .map_err(|e| anyhow::anyhow!(e))?
        .is_some();
    if fs && !RunnerInfo::find(base).is_some_and(|i| i.fs) {
        bail!(
            "the runner {} is from before [fs] in ayu.toml: it would run the program without \
             the limits on which files it reads and writes; use a runner built from the same \
             Ayu as this ayu",
            runner.display()
        );
    }
    // And one whose dependencies have lists of their own only to a runner
    // that holds each module's calls to them (SPEC §13.2).
    let modules = ayu::owners::Owners::in_module(wasm)
        .map_err(|e| anyhow::anyhow!(e))?
        .is_some();
    if modules && !RunnerInfo::find(base).is_some_and(|i| i.modules) {
        bail!(
            "the runner {} is from before dependencies' own [net] and [fs] lists: it would hold \
             their calls only to the program's lists; use a runner built from the same Ayu as \
             this ayu",
            runner.display()
        );
    }
    let (packed, how) = match RunnerInfo::find(base) {
        None => {
            eprintln!(
                "note: the runner {} is an ayu from before precompiled executables; \
                 the executable compiles the module when it starts",
                runner.display()
            );
            (
                exe::pack_v1(base, wasm),
                "compiled when it starts".to_string(),
            )
        }
        Some(info) => {
            let compiled = if info.wasmtime != this.wasmtime {
                Err(anyhow::anyhow!(
                    "the runner {} runs the code of Wasmtime {}, and this ayu compiles with \
                     Wasmtime {}; use a runner built from the same Ayu as this ayu",
                    runner.display(),
                    info.wasmtime,
                    this.wasmtime
                ))
            } else {
                // A module with threads also for greent, which runs its tasks
                // as green threads; the other code serves AYU_RUNTIME=threads
                // and a traced run (SPEC §12.9).
                // A runner that reads the sites of greent's own module gets
                // the one without trace points there.
                let green = untraced.filter(|_| info.greent_sites);
                let greent = if ayu::runtime::runs_on_greent(wasm) {
                    ayu::runtime::precompile_greent(green.unwrap_or(wasm), &info.target)
                        .map(|code| Some((code, green.map(exe::custom_sections))))
                } else {
                    Ok(None)
                };
                greent
                    .and_then(|greent| {
                        let (code, threaded) = ayu::runtime::precompile(wasm, &info.target)?;
                        Ok((code, threaded, greent))
                    })
                    .with_context(|| format!("compiling for the runner {}", runner.display()))
            };
            match compiled {
                Ok((code, threaded, greent)) => {
                    let sites = exe::custom_sections(wasm);
                    let payload = Precompiled {
                        threaded,
                        sites: &sites,
                        greent: greent.as_ref().map(|(code, _)| code.as_slice()),
                        greent_sites: greent.as_ref().and_then(|(_, sites)| sites.as_deref()),
                        code: &code,
                        net,
                        fs,
                        modules,
                    }
                    .encode();
                    let on = if greent.is_some() {
                        " (for greent and for OS threads)"
                    } else {
                        ""
                    };
                    (
                        exe::pack(base, Kind::Precompiled, &payload, debug),
                        format!("compiled for {}{on}", info.target),
                    )
                }
                Err(e) if info.jit => {
                    eprintln!("note: {e:#}; the executable compiles the module when it starts");
                    (
                        exe::pack(base, Kind::Wasm, wasm, debug),
                        "compiled when it starts".to_string(),
                    )
                }
                Err(e) => return Err(e),
            }
        }
    };
    write_new_file(output, &packed)?;
    eprintln!(
        "exe: {} runs `main` (its arguments are what `args()` returns); {:.1} MB, {how}",
        output.display(),
        packed.len() as f64 / 1e6
    );
    Ok(())
}

/// The runner `ayu build --exe` uses without `--runner`: `ayu-runner` next to
/// this `ayu`, or else this `ayu` itself, compiler and all.
fn default_runner() -> Result<PathBuf> {
    let this = std::env::current_exe().context("finding this ayu executable")?;
    let beside = this.with_file_name(format!("ayu-runner{}", std::env::consts::EXE_SUFFIX));
    if beside.is_file() {
        return Ok(beside);
    }
    eprintln!(
        "note: there is no ayu-runner next to {}, so the executable carries this whole ayu; \
         an ayu-runner makes it a few MB (SPEC §12.9)",
        this.display()
    );
    Ok(this)
}

fn main() -> ExitCode {
    // All of it on the compiler's stack (`ayu::COMPILER_STACK`), on one
    // thread rather than one for each compile.
    let result = ayu::on_compiler_stack(real_main);
    ayu::runtime::finish_compile_cache();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn real_main() -> Result<()> {
    // An executable made by `ayu build --exe` runs the program it carries.
    if let Some(result) = ayu::exe::run_embedded() {
        return result;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--runner-info"] {
        print!("{}", ayu::exe::RUNNER_INFO);
        return Ok(());
    }
    // The command's own memory is capped (`AYU_MAX_MEMORY_MB`, see
    // `runtime/footprint.rs`); an executable's, above, is not.
    ayu::runtime::watch_memory();
    // Compiled machine code is kept between runs (see `runtime/cache.rs`).
    if std::env::var_os("AYU_NO_CACHE").is_none() {
        let home = ayu::module::Fetcher::from_env().home;
        ayu::runtime::enable_compile_cache(home.join("cache").join("compiled"));
    }
    match args.first().map(String::as_str) {
        // Asking for the usage is not a mistake: it goes to stdout, with status 0.
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some("build") => {
            // `--target web` is one flag.
            let mut joined = Vec::new();
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                match (a.as_str(), it.clone().next()) {
                    ("--target" | "--runner", Some(t)) => {
                        joined.push(format!("{a}={t}"));
                        it.next();
                    }
                    _ => joined.push(a.clone()),
                }
            }
            let (flags, rest) = split_flags(&joined);
            let mut trace = true;
            let mut web = false;
            let mut verify = false;
            let mut exe = false;
            let mut runner = None;
            let mut debug = None;
            let mut updates = true;
            let mut selfhost = false;
            let mut built = None;
            for f in flags {
                if let Some(path) = f.strip_prefix("--runner=") {
                    runner = Some(PathBuf::from(path));
                    continue;
                }
                // (`ayu dev`'s own, as `ayu run --built` is: the same page as
                // it was last built, whose program has not changed since.)
                if let Some(dir) = f.strip_prefix("--built=") {
                    built = Some(PathBuf::from(dir));
                    continue;
                }
                match f.as_str() {
                    "--exe" => exe = true,
                    "--debug" => debug = Some(true),
                    "--release" => debug = Some(false),
                    "--no-trace" => trace = false,
                    "--target=web" => web = true,
                    "--target=wasi" => web = false,
                    "--verify" => verify = true,
                    "--vdom" => updates = false,
                    "--selfhost" => selfhost = true,
                    _ => bail!("unknown flag {f}\n{USAGE}"),
                }
            }
            if web && exe {
                bail!("--exe and --target web do not go together\n{USAGE}");
            }
            if !updates && !web {
                bail!("--vdom goes with --target web\n{USAGE}");
            }
            if built.is_some() && !web {
                bail!("--built goes with --target web\n{USAGE}");
            }
            if runner.is_some() && !exe {
                bail!("--runner goes with --exe\n{USAGE}");
            }
            // The mode is the host's, not the module's: a `.wasm` has none. A
            // page built for debugging keeps its functions' names, which only
            // a browser's stack traces show, and counts what each message
            // costs a derived page.
            if debug.is_some() && !exe && !web {
                bail!(
                    "--debug and --release go with --exe or --target web: the mode is the runner's, and a module runs in either\n{USAGE}"
                );
            }
            let (input, rest) = rest.split_first().context(USAGE)?;
            let output = match rest {
                [] if exe => {
                    let out = PathBuf::from(
                        Path::new(input)
                            .file_stem()
                            .map_or("main".into(), |s| s.to_string_lossy().into_owned()),
                    );
                    if out.is_dir() {
                        bail!(
                            "{} is a directory; name the executable with -o",
                            out.display()
                        );
                    }
                    out
                }
                [] if web => {
                    let stem = Path::new(input).with_extension("");
                    PathBuf::from(format!("{}-web", stem.display()))
                }
                [] => Path::new(input).with_extension("wasm"),
                [flag, out] if flag == "-o" => PathBuf::from(out),
                _ => bail!("{USAGE}"),
            };
            if let Some(built) = built {
                return write_page_around(input, &output, &built);
            }
            if selfhost && web {
                let debug = debug == Some(true);
                // (With `--verify`, what this compiler's verifier proves of
                // the page as it builds it, which the Ayu one leaves out.)
                let proved = if verify {
                    Some(Proved::of_page(input, updates)?)
                } else {
                    None
                };
                let proved = proved.as_ref().map(|p| p.path.as_path());
                let (wasm, lean, report) = build_selfhost_page(input, updates, debug, proved)?;
                return write_page(input, &output, wasm, debug, lean, report);
            }
            if selfhost {
                // (With `--verify`, this compiler's verifier says what is
                // proved, and the Ayu one leaves it out.)
                let proved = if verify {
                    Some(Proved::of(input)?)
                } else {
                    None
                };
                let proved = proved.as_ref().map(|p| p.path.as_path());
                let wasm = build_selfhost(input, trace, true, false, proved)?;
                if exe {
                    // (For greent, as below: the program without trace points.)
                    let untraced = if trace {
                        Some(build_selfhost(input, false, true, false, proved)?)
                    } else {
                        None
                    };
                    return build_exe(
                        &wasm,
                        untraced.as_deref(),
                        runner,
                        &output,
                        debug.unwrap_or(false),
                    );
                }
                return std::fs::write(&output, wasm)
                    .with_context(|| format!("writing {}", output.display()));
            }
            let options = codegen::Options {
                // Pages do not trace yet.
                trace: trace && !web,
                // A module to deploy: small functions are expanded in
                // place and have no span of their own.
                expand: true,
                compact: web,
                page: web,
                // A page built for debugging counts what it copies.
                count_copies: web && debug == Some(true),
                ..codegen::Options::default()
            };
            // An executable's code for greent is of the program without
            // trace points (see `build_exe`).
            let mut builds = vec![options];
            if exe && options.trace {
                builds.push(codegen::Options {
                    trace: false,
                    ..options
                });
            }
            // A page is updated by code written from its functions
            // (SPEC §10.4), unless `--vdom`.
            ayu::updates::derive_pages(web && updates);
            let mut built = compile_file_each(input, &builds, verify)?.into_iter();
            let wasm = built.next().expect("the first build");
            let untraced = built.next();
            if web {
                return write_page(
                    input,
                    &output,
                    wasm,
                    debug == Some(true),
                    ayu::updates::last_lean(),
                    ayu::updates::last_report(),
                );
            }
            if exe {
                return build_exe(
                    &wasm,
                    untraced.as_deref(),
                    runner,
                    &output,
                    debug.unwrap_or(false),
                );
            }
            std::fs::write(&output, wasm)
                .with_context(|| format!("writing {}", output.display()))?;
            Ok(())
        }
        Some("fmt") => {
            let check = args[1..].iter().any(|a| a == "--check");
            let mut paths: Vec<PathBuf> = args[1..]
                .iter()
                .filter(|a| *a != "--check")
                .map(PathBuf::from)
                .collect();
            if paths.is_empty() {
                paths.push(PathBuf::from("."));
            }
            let mut files = Vec::new();
            for p in &paths {
                ayu_files(p, &mut files)?;
            }
            let mut changed = 0;
            for file in &files {
                let src = std::fs::read_to_string(file)
                    .with_context(|| format!("reading {}", file.display()))?;
                let out = ayu::fmt::format(&src).map_err(|e| {
                    anyhow::anyhow!(
                        "{}:{}:{}: {}",
                        file.display(),
                        e.span.line,
                        e.span.col,
                        e.message
                    )
                })?;
                if out != src {
                    changed += 1;
                    println!("{}", file.display());
                    if !check {
                        std::fs::write(file, out)
                            .with_context(|| format!("writing {}", file.display()))?;
                    }
                }
            }
            if check && changed > 0 {
                bail!("{changed} file(s) are not formatted; run `ayu fmt`");
            }
            Ok(())
        }
        Some("check") => {
            let mut json = false;
            let mut verify = false;
            let mut coverage = false;
            let mut costs = false;
            // `--db`, and the URLs after it: `<url>`, or `name=<url>` for a
            // database with a name.
            let mut db: Option<ayu::dbcheck::Urls> = None;
            let mut inputs = Vec::new();
            let mut rest = args[1..].iter().peekable();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--json" => json = true,
                    "--verify" => verify = true,
                    "--coverage" => coverage = true,
                    "--costs" => costs = true,
                    "--db" => {
                        let urls = db.get_or_insert_default();
                        if let Some((name, url)) = rest.peek().and_then(|a| database_url(a)) {
                            rest.next();
                            // (What was given is not said: it may hold a password.)
                            if !url.contains("://") {
                                bail!("--db {name}= has no URL after it: `--db {name}=<url>`");
                            }
                            if urls.insert(name.to_string(), url.to_string()).is_some() {
                                match name {
                                    "" => bail!(
                                        "--db gives a URL without a name twice: `--db <name>=<url>` says which database it is"
                                    ),
                                    _ => bail!("--db gives the database `{name}` twice"),
                                }
                            }
                        }
                    }
                    _ => inputs.push(a),
                }
            }
            let [input] = inputs[..] else {
                bail!("{USAGE}")
            };
            if costs {
                if json || verify || coverage || db.is_some() {
                    bail!("--costs is a report of its own: run it without other flags");
                }
                // The module `ayu build` makes, with the lines.
                let program = load_to_compile(input, ayu::Mode::Build)?;
                let options = codegen::Options {
                    trace: false,
                    lines: true,
                    ..Default::default()
                };
                let wasm = ayu::generate_with(&program, options);
                let sources = ayu::hot_lines::Sources::load(Path::new(input));
                print!("{}", ayu::line_costs::report(&sources, &program, &wasm));
                return Ok(());
            }
            let mut files = Vec::new();
            // Only the reports that read the planned program need the pass
            // that plans its memory.
            let result = if verify || coverage || db.is_some() {
                ayu::check_path(Path::new(input), ayu::Mode::Test, &mut files)
            } else {
                ayu::check_path_unplanned(Path::new(input), ayu::Mode::Test, &mut files)
            };
            if json {
                let (goals, unreached) = match (&result, verify) {
                    (Ok(program), true) => match ayu::verify::verify_program(program) {
                        Ok((goals, left)) => (Some(Ok(goals)), left),
                        Err(e) => (Some(Err(e)), Vec::new()),
                    },
                    _ => (None, Vec::new()),
                };
                let covered = match (&result, coverage) {
                    (Ok(program), true) => Some(ayu::verify::coverage(program)),
                    _ => None,
                };
                // What the database says of the statements (`--db`): a
                // member of the same report.
                let asked = match (&result, &db) {
                    (Ok(program), Some(urls)) => Some(db_report(program, input, urls)),
                    _ => None,
                };
                let mut more = asked
                    .as_ref()
                    .map(|report| ayu::dbcheck::json(report, &files))
                    .unwrap_or_default();
                if !unreached.is_empty() {
                    let members: Vec<String> = unreached
                        .iter()
                        .map(|(package, n)| format!("{}:{n}", ayu::json::quote(package)))
                        .collect();
                    more += &format!(",\"unreached\":{{{}}}", members.join(","));
                }
                print!(
                    "{}",
                    ayu::holes::json_with_more(
                        input,
                        &result,
                        goals.as_ref(),
                        covered.as_ref(),
                        &more
                    )
                );
                let failed = match &goals {
                    Some(Ok(goals)) => goals
                        .iter()
                        .any(|g| matches!(g.outcome, ayu::verify::Outcome::Refuted(_))),
                    Some(Err(_)) => true,
                    None => false,
                } || match &asked {
                    Some(Ok(report)) => !report.findings.is_empty(),
                    Some(Err(_)) => true,
                    None => false,
                };
                if result.is_err() || failed {
                    ayu::runtime::finish_compile_cache();
                    std::process::exit(1);
                }
                return Ok(());
            }
            let program =
                result.map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
            print!("{}", ayu::holes::report(&program, input));
            if verify {
                let (goals, unreached) =
                    ayu::verify::verify_program(&program).map_err(|e| anyhow::anyhow!(e))?;
                let failed = report_goals(&files, &goals);
                for (package, n) in &unreached {
                    println!(
                        "not reached: {n} function(s) of {package}, which this program does not call"
                    );
                }
                if failed > 0 {
                    bail!("{failed} contract goal(s) might not hold");
                }
            }
            if coverage {
                let covered = ayu::verify::coverage(&program).map_err(|e| anyhow::anyhow!(e))?;
                report_coverage(&files, &covered);
            }
            if let Some(urls) = db {
                let report =
                    db_report(&program, input, &urls).map_err(|e| anyhow::anyhow!("--db: {e}"))?;
                for f in &report.findings {
                    let e = ayu::error::CompileError::new(f.span, f.message.as_str());
                    eprintln!("error: {}", ayu::package::describe(&files, &e));
                }
                println!(
                    "{input}: {} statement(s){} checked against the database{}",
                    report.checked,
                    match report.tables {
                        0 => String::new(),
                        n => format!(" and {n} table(s)"),
                    },
                    match report.skipped {
                        0 => String::new(),
                        n => format!(", {n} not checked ({})", ayu::dbcheck::SKIPPED),
                    }
                );
                if !report.findings.is_empty() {
                    bail!(
                        "{} problem(s) between the program and the database",
                        report.findings.len()
                    );
                }
            }
            if let Some(js) = program.js_uses.text(&files) {
                println!("{input}: {js}");
            }
            if program.holes.is_empty() {
                println!("{input}: ok");
            } else {
                println!(
                    "{input}: ok, with {} unfinished hole(s)",
                    program.holes.len()
                );
            }
            Ok(())
        }
        Some("bench") => {
            let mut json = false;
            let mut options = ayu::runtime::BenchOptions::default();
            let (mut save, mut compare) = (None, None);
            // `--selfhost`: the benches built by the compiler written in Ayu.
            let mut selfhost = false;
            let mut rest = Vec::new();
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                let mut value = |flag: &str, what: &str| -> Result<String> {
                    it.next()
                        .cloned()
                        .with_context(|| format!("{flag} needs {what}"))
                };
                let number = |flag: &str, v: String| -> Result<u64> {
                    v.parse()
                        .with_context(|| format!("{flag} needs a number, not {v}"))
                };
                match a.as_str() {
                    "--json" => json = true,
                    "--time" => {
                        let ms = number("--time", value("--time", "a number of milliseconds")?)?;
                        options.time = std::time::Duration::from_millis(ms.max(1));
                    }
                    "--samples" => {
                        let n = number("--samples", value("--samples", "a number")?)?;
                        options.samples = n.clamp(1, 1000) as usize;
                    }
                    "--save" => save = Some(value("--save", "a directory")?),
                    "--compare" => compare = Some(value("--compare", "a directory")?),
                    "--selfhost" => selfhost = true,
                    _ => rest.push(a.as_str()),
                }
            }
            let (input, filter) = match rest.as_slice() {
                [input] => (*input, ""),
                [input, filter] => (*input, *filter),
                _ => bail!("{USAGE}"),
            };
            if save.is_some() && compare.is_some() {
                bail!(
                    "--save keeps this module and --compare measures against a saved one: give one of them"
                );
            }
            // (With --selfhost, this compiler's check of the program is
            // made only for a trace, below.)
            let typed = if selfhost {
                None
            } else {
                Some(load_to_compile(input, ayu::Mode::Bench)?)
            };
            let wasm = match &typed {
                Some(typed) => ayu::generate_benches(typed),
                None => build_selfhost_benches(input, false)?,
            };
            if ayu::runtime::bench_names(&wasm).is_empty() {
                bail!("{input} has no `bench \"name\" {{ ... }}` block");
            }
            // One module to a directory: the program's benches.
            let saved = |dir: &str| Path::new(dir).join("bench.wasm");
            if let Some(dir) = &save {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {dir}"))?;
                let path = saved(dir);
                std::fs::write(&path, &wasm)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            let before = match &compare {
                Some(dir) => {
                    let path = saved(dir);
                    Some(std::fs::read(&path).with_context(|| {
                        format!(
                            "reading {}: `ayu bench {input} --save {dir}` writes it",
                            path.display()
                        )
                    })?)
                }
                None => None,
            };
            // One hash seed for every sample (SPEC §4, "The hash seed").
            let options = ayu::runtime::BenchOptions {
                hash_seed: Some(ayu::runtime::run_hash_seed()?),
                ..options
            };
            let results = ayu::runtime::run_benches(&wasm, before.as_deref(), filter, options)?;
            // With an OTLP endpoint, the results go out as metrics, and one
            // more round of each bench, with trace points, as a trace
            // (SPEC §12.11).
            if let Some(url) = ayu::trace::otlp_metrics_endpoint() {
                export_bench_metrics(&url, Path::new(input), &results);
            }
            if let Some(url) = ayu::trace::otlp_endpoint() {
                let traced = match &typed {
                    Some(typed) => ayu::generate(typed),
                    None => build_selfhost_benches(input, true)?,
                };
                export_bench_trace(&url, Path::new(input), &traced, &results, options.hash_seed);
            }
            if json {
                for r in &results {
                    println!("{}", r.to_json());
                }
            } else {
                let same = before.as_deref() == Some(&wasm[..]);
                print!(
                    "{}",
                    ayu::runtime::bench_report(&results, before.is_some(), same)
                );
                if let Some(dir) = &save {
                    println!(
                        "saved in {dir}: `ayu bench {input} --compare {dir}` measures against it"
                    );
                }
            }
            if results.iter().any(|r| r.now.is_err()) {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("test") => {
            let mut json = false;
            let mut options = ayu::runtime::TestOptions::default();
            let mut debug = None;
            let mut rest: Vec<PathBuf> = Vec::new();
            let mut name = String::new();
            let mut jobs = None;
            // `--affected [<rev>]`: `Some(None)` without a revision.
            let mut affected: Option<Option<String>> = None;
            // `--mutate [--in-diff [<rev>]]`.
            let mut mutate = false;
            let mut in_diff: Option<Option<String>> = None;
            // `--selfhost`: the tests built by the compiler written in Ayu.
            let mut selfhost = false;
            // `--trace[=<file>]`: the traced runs, for Perfetto.
            let mut trace_file: Option<String> = None;
            let mut it = args[1..].iter().peekable();
            while let Some(a) = it.next() {
                if a == "--affected" || a == "--in-diff" {
                    // What follows is the revision if git knows it and it is
                    // not a path.
                    let rev = it
                        .next_if(|r| !r.starts_with('-') && !Path::new(r).exists() && is_commit(r))
                        .cloned();
                    if a == "--affected" {
                        affected = Some(rev);
                    } else {
                        in_diff = Some(rev);
                    }
                    continue;
                }
                let mut number = |flag: &str| -> Result<u64> {
                    let v = it
                        .next()
                        .with_context(|| format!("{flag} needs a number"))?;
                    v.parse()
                        .with_context(|| format!("{flag} needs a number, not {v}"))
                };
                match a.as_str() {
                    "--json" => json = true,
                    "--mutate" => mutate = true,
                    "--selfhost" => selfhost = true,
                    "--trace" => trace_file = Some("trace.json".to_string()),
                    _ if a.starts_with("--trace=") => {
                        trace_file = Some(a["--trace=".len()..].to_string())
                    }
                    "--debug" => debug = Some(true),
                    "--release" => debug = Some(false),
                    "--seed" => options.seed = number("--seed")?,
                    "--explore" => options.explore = number("--explore")?.max(1),
                    "--max-work" => options.max_work = number("--max-work")?.max(1),
                    "--systematic" => options.preemptions = Some(options.preemptions.unwrap_or(2)),
                    "--preemptions" => {
                        options.preemptions =
                            Some(number("--preemptions")?.min(u32::MAX as u64) as u32)
                    }
                    "--schedule" => {
                        let key = it
                            .next()
                            .context("--schedule needs a schedule, such as 0.1.2")?;
                        options.schedule = Some(ayu::sched::Path::parse(key).with_context(|| {
                            format!("--schedule needs numbers joined by dots, such as 0.1.2, not {key}")
                        })?);
                    }
                    "--name" => {
                        name = it
                            .next()
                            .context("--name needs a test's name, or part of it")?
                            .clone()
                    }
                    "-j" | "--jobs" => jobs = Some(number("-j")?.clamp(1, 256) as usize),
                    _ if a.starts_with('-') => bail!("{USAGE}"),
                    _ => rest.push(PathBuf::from(a)),
                }
            }
            options.debug = debug.unwrap_or_else(|| ayu::runtime::debug_from_env(true));
            // With no path, the whole project: where ayu.toml is, above here.
            let paths = if rest.is_empty() {
                let here = std::env::current_dir()?;
                let root = ayu::package::project_root(&here);
                vec![if root == here {
                    PathBuf::from(".")
                } else {
                    root
                }]
            } else {
                rest
            };
            let units = ayu::testplan::units(&paths).map_err(|e| anyhow::anyhow!(e))?;
            if units.is_empty() {
                let shown: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                println!("{}: no tests", shown.join(" "));
                return Ok(());
            }
            // One limit for the packages' compiling and all their tests.
            let shared = std::sync::Arc::new(ayu::runtime::Jobs::new(
                jobs.unwrap_or_else(ayu::testplan::default_jobs),
            ));
            // With an OTLP endpoint, each package's tests are sent as a
            // trace (SPEC §12.7).
            let otlp = ayu::trace::otlp_endpoint();
            let trace_seed = std::hash::BuildHasher::hash_one(
                &std::collections::hash_map::RandomState::new(),
                "ayu test",
            );
            if selfhost && mutate {
                bail!("--mutate plants its mutants with this compiler: run it without --selfhost");
            }
            // A test kept as passed is not run, and so not traced: with
            // --trace or an OTLP endpoint, every test runs. Nor is one that
            // passed as this compiler built it kept for the Ayu one's.
            let kept = if trace_file.is_some() || otlp.is_some() || selfhost {
                None
            } else {
                ayu::testcache::passes(&options).map(std::sync::Arc::new)
            };
            let options = ayu::runtime::TestOptions {
                jobs: Some(shared.clone()),
                kept,
                trace: otlp.is_some() || trace_file.is_some(),
                ..options
            };
            let traced: std::sync::Mutex<Vec<(String, ayu::trace::TestRun)>> = Default::default();
            if in_diff.is_some() && !mutate {
                bail!("--in-diff goes with --mutate: it picks the mutants of the lines changed");
            }
            if mutate {
                if affected.is_some() || !name.is_empty() {
                    bail!(
                        "--mutate runs every test that reaches a mutant: it takes no --affected or --name"
                    );
                }
                let rev = match in_diff {
                    Some(Some(r)) => Some(r),
                    Some(None) => Some(default_base()?),
                    None => None,
                };
                return mutate_tests(&units, &options, json, rev.as_deref());
            }
            // With --affected, the other version, to compare each test with.
            let before = match &affected {
                Some(rev) => {
                    let rev = match rev {
                        Some(r) => r.clone(),
                        None => default_base()?,
                    };
                    Some(Before::extract(&rev)?)
                }
                None => None,
            };
            // With --selfhost, every module first, one at a time: the Ayu
            // compiler runs in this process, in its own directory, which no
            // test running meanwhile may see as its own.
            let mut selfhosted = std::collections::HashMap::new();
            if selfhost {
                for unit in &units {
                    if !selfhosted.contains_key(&unit.path) {
                        let built = build_selfhost_tests(&unit.path).map_err(|e| format!("{e:#}"));
                        selfhosted.insert(unit.path.clone(), built);
                    }
                }
            }
            let mut unaffected = 0;
            let (mut passed, mut failed, mut broken, mut shown) = (0, 0, 0, 0);
            ayu::testplan::run_ordered(
                &units,
                shared.limit(),
                |unit| {
                    // (The module kept is this compiler's.)
                    let kept = ayu::testcache::dir().filter(|_| !selfhost);
                    let wasm = match kept
                        .as_deref()
                        .and_then(|d| ayu::testcache::get(d, &unit.path))
                    {
                        Some(wasm) => wasm,
                        None if selfhost => match selfhosted.get(&unit.path) {
                            Some(Ok(wasm)) => wasm.clone(),
                            Some(Err(e)) => bail!("{e}"),
                            None => bail!("the compiler written in Ayu built no tests for this"),
                        },
                        None => {
                            let _job = shared.take();
                            let mut files = Vec::new();
                            let program = ayu::check_path_with(
                                &unit.path,
                                ayu::Mode::Test,
                                &mut files,
                                |p| {
                                    ayu::std_proofs::apply(p);
                                },
                            )
                            .map_err(|e| {
                                anyhow::anyhow!("{}", ayu::package::describe(&files, &e))
                            })?;
                            let wasm = ayu::generate_tests(&program);
                            if let Some(d) = &kept {
                                ayu::testcache::put(d, &unit.path, &files, &wasm);
                            }
                            wasm
                        }
                    };
                    // With --affected, only the tests whose code differs from
                    // the other version's, and those it did not have.
                    let mut only = unit.only.clone();
                    let mut left_out = 0;
                    if let Some(before) = &before {
                        let same = {
                            let _job = shared.take();
                            before.same_tests(&unit.path, &wasm)
                        };
                        let all = ayu::runtime::fingerprints(&wasm);
                        let picked: Vec<String> = all
                            .into_iter()
                            .map(|(n, _)| n)
                            .filter(|n| only.as_ref().is_none_or(|o| o.contains(n)))
                            .filter(|n| n.contains(&name))
                            .collect();
                        let run: Vec<String> = picked
                            .iter()
                            .filter(|n| !same.contains(*n))
                            .cloned()
                            .collect();
                        left_out = picked.len() - run.len();
                        only = Some(run);
                    }
                    let results = ayu::runtime::run_tests_with(
                        &wasm,
                        &name,
                        ayu::runtime::TestOptions {
                            only,
                            ..options.clone()
                        },
                    );
                    if let Some(url) = &otlp {
                        export_test_traces(url, &unit.path, &results, trace_seed);
                    }
                    if trace_file.is_some() {
                        let file = unit.path.display().to_string();
                        traced.lock().unwrap().extend(
                            results
                                .iter()
                                .flat_map(|r| r.traces.iter().map(|t| (file.clone(), t.clone()))),
                        );
                    }
                    Ok::<_, anyhow::Error>((results, left_out))
                },
                |i, outcome| {
                    let input = units[i].path.display().to_string();
                    match outcome {
                        // With --name or --affected, a package none of whose
                        // tests is picked is left out.
                        Ok((results, left_out))
                            if results.is_empty() && (!name.is_empty() || before.is_some()) =>
                        {
                            unaffected += left_out;
                        }
                        Ok((results, left_out)) => {
                            unaffected += left_out;
                            shown += 1;
                            let f = print_test_results(&input, &results, &options, json);
                            failed += f;
                            passed += results.len() - f;
                        }
                        Err(e) => {
                            broken += 1;
                            shown += 1;
                            eprintln!("error: {e:#}");
                        }
                    }
                },
            );
            if let Some(before) = &before
                && !json
            {
                println!(
                    "{unaffected} test(s) left out: their code is as it was at {}",
                    before.rev
                );
            }
            if shown == 0 && !json && before.is_some() {
                println!("no test is affected by the changes");
            } else if shown == 0 && !json {
                println!("no test is named like `{name}`");
            } else if shown > 1 && !json {
                let broken = if broken > 0 {
                    format!(", {broken} did not compile")
                } else {
                    String::new()
                };
                println!("{shown} packages: {passed} passed, {failed} failed{broken}");
            }
            if let Some(file) = &trace_file {
                let mut runs = traced.into_inner().unwrap();
                runs.sort_by_key(|(_, r)| r.start_unix_nanos);
                std::fs::write(file, ayu::trace::chrome_tests_json(&runs))
                    .with_context(|| format!("writing {file}"))?;
                eprintln!(
                    "trace: {} runs of tests written to {file} (open it at https://ui.perfetto.dev)",
                    runs.len()
                );
            }
            if failed > 0 || broken > 0 {
                ayu::runtime::finish_compile_cache();
                std::process::exit(1);
            }
            Ok(())
        }
        Some("version") => {
            use ayu::lang_version::{CHANGES, CURRENT, OLDEST, describe_changes};
            match &args[1..] {
                [] => {
                    println!("ayu {}", env!("AYU_VERSION"));
                    // The time zones a program carries (SPEC §4).
                    println!("tzdata {}", ayu::tzdata::version());
                    if OLDEST == CURRENT {
                        println!("language version {CURRENT}");
                    } else {
                        println!("language versions {OLDEST} to {CURRENT}");
                    }
                }
                [f] if f == "--changes" => print!("{}", describe_changes(CHANGES)),
                [f] if f == "--experimental" => print!(
                    "{}",
                    ayu::experimental::describe(ayu::experimental::FEATURES)
                ),
                _ => bail!("{USAGE}"),
            }
            Ok(())
        }
        Some("get") => {
            let cwd = std::env::current_dir()?;
            let root = ayu::package::project_root(&cwd);
            let root = if root.join("ayu.toml").is_file() {
                root
            } else {
                cwd
            };
            let fetcher = ayu::module::Fetcher::from_env();
            let (list, deps) = ayu::module::get(&fetcher, &root, &args[1..])
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            for m in &list {
                // A dependency of the project shows its grant; others run under one.
                match deps.iter().find(|d| d.path == m.path) {
                    Some(d) if d.caps.is_empty() => println!("{} {}  (pure)", m.path, m.version),
                    Some(d) => println!("{} {}  (with {})", m.path, m.version, d.caps),
                    None => println!("{} {}", m.path, m.version),
                }
            }
            // Say now what the build will refuse: a module that declares more
            // than it was granted (after an update, typically).
            for d in &deps {
                let Some(m) = list.iter().find(|m| m.path == d.path) else {
                    continue;
                };
                let used = ayu::budget::module_caps(&fetcher.dir(&m.path, m.version), &m.path);
                let extra = used.minus(d.caps);
                if !extra.is_empty() {
                    eprintln!(
                        "warning: {} {} uses {extra}, which ayu.toml does not grant it; builds fail until it is granted (caps = [...]) or the update is undone",
                        m.path, m.version
                    );
                }
            }
            Ok(())
        }
        Some("lint") => {
            let mut fix = false;
            let mut json = false;
            let mut inputs = Vec::new();
            for a in &args[1..] {
                match a.as_str() {
                    "--fix" => fix = true,
                    "--json" => json = true,
                    _ => inputs.push(a.as_str()),
                }
            }
            let input = match inputs[..] {
                [] => ".",
                [one] => one,
                _ => bail!("{USAGE}"),
            };
            if fix && let Some(std) = ayu::lint::std_package(Path::new(input)) {
                bail!("{std} is built into the compiler: fix it in the compiler's source, src/std");
            }
            let findings = ayu::lint::lint(Path::new(input)).map_err(|e| anyhow::anyhow!(e))?;
            let denied = findings
                .iter()
                .filter(|f| f.level == ayu::lint::Level::Deny)
                .count();
            if json {
                print!("{}", ayu::lint::json(&findings));
            } else {
                for f in &findings {
                    let level = match f.level {
                        ayu::lint::Level::Deny => "error",
                        _ => "warning",
                    };
                    let fix = match &f.fix {
                        Some((what, _)) if !fix => format!(" (fix: {what})"),
                        _ => String::new(),
                    };
                    println!(
                        "{}:{}:{}: {level}[{} {}]: {}{fix}",
                        f.file.display(),
                        f.span.line,
                        f.span.col,
                        f.rule.code,
                        f.rule.name,
                        f.message
                    );
                }
            }
            if fix {
                // A fix can make another possible (a callee drops a
                // capability, so its callers can too): until none is left.
                let mut total = 0;
                let mut findings = findings;
                for _ in 0..10 {
                    let n = ayu::lint::fix(&findings).map_err(|e| anyhow::anyhow!(e))?;
                    if n == 0 {
                        break;
                    }
                    total += n;
                    findings = ayu::lint::lint(Path::new(input)).map_err(|e| anyhow::anyhow!(e))?;
                }
                eprintln!("fixed {total} finding(s)");
                return Ok(());
            }
            if !json && !findings.is_empty() {
                eprintln!(
                    "{} finding(s); `ayu lint --fix` fixes {}",
                    findings.len(),
                    findings.iter().filter(|f| f.fix.is_some()).count()
                );
            }
            if denied > 0 {
                bail!("{denied} finding(s) at level deny");
            }
            Ok(())
        }
        Some("fill") => {
            let mut tries = 3;
            let mut inputs = Vec::new();
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                if a == "--tries" {
                    tries = it
                        .next()
                        .and_then(|n| n.parse().ok())
                        .filter(|n| *n > 0)
                        .context("--tries needs a positive number")?;
                } else {
                    inputs.push(a);
                }
            }
            let [input] = inputs[..] else {
                bail!("{USAGE}")
            };
            let cmd = std::env::var("AYU_FILL_CMD").map_err(|_| {
                anyhow::anyhow!(
                    "set AYU_FILL_CMD to a command that reads a prompt on stdin and prints the code, e.g. `claude -p`"
                )
            })?;
            let mut model = |prompt: &str| run_model(&cmd, prompt);
            let filled = ayu::fill::fill(Path::new(input), tries, &mut model, &mut |m| {
                eprintln!("{m}")
            })
            .map_err(|e| anyhow::anyhow!(e))?;
            if filled.is_empty() {
                println!("{input}: no holes to fill");
            } else {
                println!("{input}: filled {} hole(s)", filled.len());
            }
            Ok(())
        }
        Some("lsp") => {
            if args.len() > 1 {
                bail!("{USAGE}");
            }
            let stdin = std::io::stdin();
            ayu::lsp::serve(std::io::BufReader::new(stdin), std::io::stdout())?;
            Ok(())
        }
        Some("docs") => {
            let check = args[1..].iter().any(|a| a == "--check");
            let dir = match args[1..].iter().position(|a| a == "-o") {
                Some(i) => args
                    .get(i + 2)
                    .ok_or_else(|| anyhow::anyhow!("{USAGE}"))?
                    .clone(),
                None => "docs".to_string(),
            };
            if let Some(f) = args[1..]
                .iter()
                .find(|a| *a != "--check" && *a != "-o" && **a != dir)
            {
                bail!("unexpected {f}\n{USAGE}");
            }
            let pages = ayu::docs::pages().map_err(|e| anyhow::anyhow!(e))?;
            let mut stale = Vec::new();
            for page in &pages {
                let path = Path::new(&dir).join(&page.file);
                let parent = path.parent().unwrap_or(Path::new(&dir));
                if std::fs::read_to_string(&path).ok().as_deref() == Some(page.markdown.as_str()) {
                    continue;
                }
                if check {
                    stale.push(path.display().to_string());
                } else {
                    std::fs::create_dir_all(parent)?;
                    std::fs::write(&path, &page.markdown)?;
                }
            }
            let undocumented: usize = pages.iter().map(|p| p.undocumented.len()).sum();
            if undocumented > 0 {
                eprintln!("{undocumented} public items have no `///` comment");
            }
            if !stale.is_empty() {
                bail!(
                    "not made from the code as it is now (run `ayu docs`): {}",
                    stale.join(", ")
                );
            }
            Ok(())
        }
        Some("mcp") => {
            if args.len() > 1 {
                bail!("{USAGE}");
            }
            let stdin = std::io::stdin();
            ayu::mcp::serve(stdin.lock(), std::io::stdout())?;
            Ok(())
        }
        Some("diff") => {
            let json = args[1..].iter().any(|a| a == "--json");
            let all = args[1..].iter().any(|a| a == "--all");
            let inputs = args[1..].iter().any(|a| a == "--inputs");
            // Programs whose tests' calls are recorded, and runs' recordings
            // (`.ayurec`) replayed, for `--inputs`.
            let from: Vec<&str> = args[1..]
                .iter()
                .filter_map(|a| a.strip_prefix("--from="))
                .collect();
            let rest: Vec<&String> = args[1..].iter().filter(|a| !a.starts_with("--")).collect();
            if let Some(f) = args[1..].iter().find(|a| {
                a.starts_with("--")
                    && !a.starts_with("--from=")
                    && !["--json", "--all", "--inputs"].contains(&a.as_str())
            }) {
                bail!("unknown flag {f}\n{USAGE}");
            }
            if !from.is_empty() && !inputs {
                bail!("--from is for --inputs\n{USAGE}");
            }
            // <old-rev> [<new-rev>] [<program>]: a program is a path that exists.
            let (old_rev, new_rev, program) = match rest.as_slice() {
                [old] => (old.as_str(), None, "."),
                [old, p] if Path::new(p).exists() => (old.as_str(), None, p.as_str()),
                [old, new] => (old.as_str(), Some(new.as_str()), "."),
                [old, new, p] => (old.as_str(), Some(new.as_str()), p.as_str()),
                _ => bail!("{USAGE}"),
            };
            let old_tree = GitTree::extract(old_rev)?;
            let new_tree = new_rev.map(GitTree::extract).transpose()?;
            // A standard package (`src/std/json`) is compared as a program that
            // imports it, with every standard package of that version.
            let std = std_package_dir(program);
            let load_at = |root: Option<&GitTree>| -> Result<ayu::typeck::TProgram> {
                let at = |p: &str| match root {
                    Some(t) => t.path_of(p),
                    None => PathBuf::from(p),
                };
                let mut files = Vec::new();
                match &std {
                    Some((name, dir)) => ayu::check_std_from(
                        &format!("std/{name}"),
                        &at(dir),
                        ayu::Mode::Build,
                        &mut files,
                    ),
                    None => ayu::check_path(&at(program), ayu::Mode::Build, &mut files),
                }
                .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))
            };
            let old = load_at(Some(&old_tree)).with_context(|| format!("at {old_rev}"))?;
            let new = load_at(new_tree.as_ref())
                .with_context(|| format!("at {}", new_rev.unwrap_or("the working tree")))?;
            let entries = ayu::diff::compare(&old, &new).map_err(|e| anyhow::anyhow!(e))?;
            if json {
                let es: Vec<String> = entries.iter().map(|e| e.json()).collect();
                println!("[{}]", es.join(","));
                return Ok(());
            }
            let mut counts = std::collections::BTreeMap::new();
            for e in &entries {
                let kind = e.describe().split(':').next().unwrap_or("").to_string();
                *counts.entry(kind).or_insert(0) += 1;
                if all || e.changed() {
                    println!("{}", e.describe());
                }
            }
            let summary: Vec<String> = counts.iter().map(|(k, n)| format!("{n} {k}")).collect();
            println!(
                "diff {old_rev}..{}: {}",
                new_rev.unwrap_or("working tree"),
                if summary.is_empty() {
                    "no functions".to_string()
                } else {
                    summary.join(", ")
                }
            );
            if inputs {
                // Those not compared, by the name their package writes:
                // `std/json:number` is `number`; a method is left out.
                let prefix = std.as_ref().map(|(name, _)| format!("std/{name}"));
                let names: Vec<String> = entries
                    .iter()
                    .filter(|e| matches!(e.change, ayu::diff::Change::Unchecked(_)))
                    .filter_map(|e| match &prefix {
                        Some(p) => e
                            .func
                            .strip_prefix(p.as_str())?
                            .get(1..)
                            .map(str::to_string),
                        None => Some(e.func.clone()),
                    })
                    .filter(|n| !n.contains(['.', ':']))
                    .collect();
                // Each version as `ayu diff` loaded it, before it is checked.
                let ast_at = |root: Option<&GitTree>| -> Result<(ayu::ast::Program, Vec<PathBuf>)> {
                    let at = |p: &str| match root {
                        Some(t) => t.path_of(p),
                        None => PathBuf::from(p),
                    };
                    let mut files = Vec::new();
                    let ast = ayu::on_compiler_stack(|| match &std {
                        Some((name, dir)) => ayu::package::load_text_with(
                            &format!("import \"std/{name}\"\n"),
                            &mut files,
                            Some(&at(dir)),
                        ),
                        None => {
                            ayu::package::load_versioned(&at(program), &mut files).map(|(p, _)| p)
                        }
                    })
                    .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
                    Ok((ast, files))
                };
                let (old_ast, _) = ast_at(Some(&old_tree))?;
                let (new_ast, files) = ast_at(new_tree.as_ref())?;
                let package = prefix.clone().unwrap_or_default();
                // The calls the tests of each `--from` program make, with
                // the new version.
                let mut recorded = ayu::diff_inputs::Recorded::new();
                if !names.is_empty() {
                    let at = |p: &str| match &new_tree {
                        Some(t) => t.path_of(p),
                        None => PathBuf::from(p),
                    };
                    let std_root = std.as_ref().map(|(_, dir)| at(dir));
                    for p in &from {
                        // A run's recording is replayed on the program's
                        // new version; another program's tests are run.
                        let replayed = p.ends_with(".ayurec");
                        let loaded_from = if replayed { at(program) } else { at(p) };
                        let mut files = Vec::new();
                        let loaded = ayu::on_compiler_stack(|| {
                            ayu::package::load_versioned_with(
                                &loaded_from,
                                &mut files,
                                std_root.as_deref(),
                            )
                        });
                        let done = match loaded {
                            Ok((ast, _)) if replayed => ayu::diff_inputs::record_replayed(
                                Path::new(p),
                                &ast,
                                &files,
                                &package,
                                &names,
                                &mut recorded,
                            ),
                            Ok((ast, _)) => ayu::diff_inputs::record(
                                &ast,
                                &files,
                                &package,
                                &names,
                                &mut recorded,
                            ),
                            Err(e) => Err(ayu::package::describe(&files, &e)),
                        };
                        if let Err(e) = done {
                            let first = e.lines().next().unwrap_or("");
                            println!("inputs: not recorded from {p}: {first}");
                        }
                    }
                }
                let found = ayu::diff_inputs::compare(
                    &old_ast, &new_ast, &files, &package, &names, &recorded,
                );
                for f in &found {
                    println!("{}", f.describe());
                }
                let count = |same: bool| {
                    found
                        .iter()
                        .filter(|f| {
                            matches!(f.outcome, ayu::diff_inputs::Outcome::Same { .. }) == same
                                && !matches!(f.outcome, ayu::diff_inputs::Outcome::NotRun(_))
                        })
                        .count()
                };
                let not_run = found
                    .iter()
                    .filter(|f| matches!(f.outcome, ayu::diff_inputs::Outcome::NotRun(_)))
                    .count();
                println!(
                    "inputs: {} the same, {} different, {not_run} not run",
                    count(true),
                    count(false)
                );
            }
            Ok(())
        }
        Some("compat") => {
            if !compat(&args[1..])? {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("certificate") => {
            if !certificate::run(&args[1..])? {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("why") => why(&args[1..]),
        Some("dev") => dev(&args[1..]),
        Some("caps") => {
            let json = args[1..].iter().any(|a| a == "--json");
            let rest: Vec<&String> = args[1..].iter().filter(|a| *a != "--json").collect();
            let [input] = rest[..] else { bail!("{USAGE}") };
            let program = load(input, ayu::Mode::Build)?;
            let (peers, dirs, _) =
                ayu::owners::of_program(Path::new(input)).map_err(|e| anyhow::anyhow!(e))?;
            if json {
                print!(
                    "{}",
                    ayu::caps::report_json(&program, peers.as_ref(), dirs.as_ref())
                );
            } else {
                print!(
                    "{}",
                    ayu::caps::report_with(&program, peers.as_ref(), dirs.as_ref())
                );
            }
            Ok(())
        }
        Some("screens") => {
            // ayu screens <program> [--depth N] [--text S]... [-o dir]
            let mut input = None;
            let mut depth = 3i64;
            let mut texts: Vec<String> = Vec::new();
            let mut out = None;
            let mut rest = args[1..].iter();
            while let Some(a) = rest.next() {
                match a.as_str() {
                    "--depth" => {
                        depth = rest
                            .next()
                            .and_then(|d| d.parse().ok())
                            .filter(|d| *d >= 0)
                            .ok_or_else(|| anyhow::anyhow!("--depth takes a number of steps"))?;
                    }
                    "--text" => texts.push(
                        rest.next()
                            .ok_or_else(|| anyhow::anyhow!("--text takes a text to type"))?
                            .clone(),
                    ),
                    "-o" => {
                        out = Some(PathBuf::from(
                            rest.next().ok_or_else(|| anyhow::anyhow!("{USAGE}"))?,
                        ))
                    }
                    _ if input.is_none() && !a.starts_with('-') => input = Some(a.clone()),
                    _ => bail!("{USAGE}"),
                }
            }
            let Some(input) = input else { bail!("{USAGE}") };
            if texts.is_empty() {
                texts = vec![String::new(), "text".to_string()];
            }
            let mut files = Vec::new();
            let typed =
                ayu::check_path_edited(Path::new(&input), ayu::Mode::Build, &mut files, |p| {
                    ayu::screens::add_entry(p, &texts, depth)
                })
                .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
            let wasm = ayu::generate(&typed);
            let (_, host) = ayu::runtime::run(&wasm, ayu::screens::ENTRY, &[], false)?;
            let printed: Vec<String> = host
                .output
                .iter()
                .filter_map(|v| match v {
                    ayu::runtime::Value::Str(s) => Some(s.clone()),
                    ayu::runtime::Value::Int(n) => Some(n.to_string()),
                    ayu::runtime::Value::Stderr(_) => None,
                })
                .collect();
            let screens = ayu::screens::read(&printed);
            let stem = Path::new(&input).with_extension("");
            let dir = out.unwrap_or_else(|| PathBuf::from(format!("{}-screens", stem.display())));
            std::fs::create_dir_all(&dir)?;
            let title = stem
                .file_name()
                .map_or_else(|| input.clone(), |n| n.to_string_lossy().into_owned());
            std::fs::write(
                dir.join("index.html"),
                ayu::screens::catalog(&title, &screens),
            )?;
            std::fs::write(dir.join("screens.txt"), ayu::screens::text(&screens))?;
            println!(
                "{} screens within {depth} steps: {} and {}",
                screens.len(),
                dir.join("index.html").display(),
                dir.join("screens.txt").display()
            );
            Ok(())
        }
        Some("endpoints") => {
            let [_, input] = args.as_slice() else {
                bail!("{USAGE}")
            };
            // What is listed is a program that compiles.
            load(input, ayu::Mode::Build)?;
            let mut files = Vec::new();
            let list = ayu::package::load(Path::new(input), &mut files)
                .and_then(|program| ayu::endpoints::report(&program))
                .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
            print!("{list}");
            Ok(())
        }
        Some("replay")
            if args[1..].iter().any(|a| {
                a == "--list"
                    || ["--override", "--inject", "--against"]
                        .iter()
                        .any(|f| a == f || a.starts_with(&format!("{f}=")))
            }) =>
        {
            counterfactual(&args[1..])
        }
        Some(cmd @ ("run" | "replay")) => {
            let replaying = cmd == "replay";
            // After `--`: the program's own arguments.
            let (ours, program_args) = match args[1..].iter().position(|a| a == "--") {
                Some(i) if !replaying => (&args[1..1 + i], args[2 + i..].to_vec()),
                _ => (&args[1..], Vec::new()),
            };
            let (flags, rest) = split_flags(ours);
            let mut trace_file = None;
            let mut profile_file = None;
            let mut sample_file: Option<String> = None;
            let mut counts = false;
            let mut perf_map = false;
            let mut record = None;
            let mut verify = false;
            let mut selfhost = false;
            let mut debug = None;
            // `ayu dev`'s own, and so not in the usage: the module it built of
            // the program (`dev::build_server`).
            let mut built: Option<String> = None;
            for f in flags {
                match f.split_once('=') {
                    None if f == "--debug" && !replaying => debug = Some(true),
                    None if f == "--release" && !replaying => debug = Some(false),
                    None if f == "--record" && !replaying => record = Some(None),
                    Some(("--record", file)) if !replaying => record = Some(Some(file.to_string())),
                    Some(("--built", file)) if !replaying => built = Some(file.to_string()),
                    None if f == "--perf-map" => perf_map = true,
                    None if f == "--verify" && !replaying => verify = true,
                    None if f == "--selfhost" && !replaying => selfhost = true,
                    None if f == "--trace" => trace_file = Some("trace.json".to_string()),
                    Some(("--trace", file)) => trace_file = Some(file.to_string()),
                    None if f == "--sample" && !replaying => {
                        sample_file = Some("sample.folded".to_string());
                    }
                    Some(("--sample", file)) if !replaying => sample_file = Some(file.to_string()),
                    None if f == "--counts" && !replaying => counts = true,
                    None if f == "--profile" => profile_file = Some("profile.folded".to_string()),
                    Some(("--profile", file)) => profile_file = Some(file.to_string()),
                    _ => bail!("unknown flag {f}\n{USAGE}"),
                }
            }
            let otlp = ayu::trace::otlp_endpoint();
            let tracing = trace_file.is_some() || profile_file.is_some() || otlp.is_some();
            // Trace points and a recording's hooks are calls of the host's,
            // which would be in every sample.
            if sample_file.is_some() && (tracing || record.is_some()) {
                bail!(
                    "--sample measures the program as it runs alone: run it without --trace, --profile, --record and OTEL_EXPORTER_OTLP_ENDPOINT"
                );
            }
            if counts && (tracing || record.is_some() || sample_file.is_some()) {
                bail!(
                    "--counts runs a module of its own: run it without --sample, --trace, --profile, --record and OTEL_EXPORTER_OTLP_ENDPOINT"
                );
            }
            // The Ayu compiler writes trace points and a recording's hooks,
            // but not the lines a sample or a count is taken by.
            if selfhost && (sample_file.is_some() || counts || built.is_some()) {
                bail!(
                    "--selfhost runs the program as the compiler written in Ayu builds it, which writes no lines for --sample or --counts: run it without those"
                );
            }
            if sample_file.is_some() && !CAN_SAMPLE {
                bail!("--sample works on macOS and Linux, on arm64 and x86-64");
            }
            let (input, rest) = rest.split_first().context(USAGE)?;
            // A run is a debug run unless asked otherwise; a replay runs in
            // the mode of the run it repeats (SPEC §12.12).
            let mut debug = debug.unwrap_or_else(|| ayu::runtime::debug_from_env(true));
            // The run's hash seed (SPEC §4, "The hash seed"): drawn once, or
            // AYU_DEBUG_HASH_SEED's; a replay's is the recording's.
            let hash_seed;
            // What to run: a program, or the module a recording holds.
            let (wasm, name, int_args, replay, record_file) = if replaying {
                if !rest.is_empty() {
                    bail!("{USAGE}");
                }
                let (replay, header) =
                    ayu::replay::Replay::load(Path::new(input)).map_err(|e| anyhow::anyhow!(e))?;
                if let Some(w) = replay.warning(&header) {
                    eprintln!("{w}");
                }
                let r = std::sync::Arc::new(replay);
                debug = header.debug;
                hash_seed = header.hash_seed;
                (header.wasm, header.entry, header.args, Some(r), None)
            } else {
                hash_seed = Some(ayu::runtime::run_hash_seed()?);
                let (name, int_args) = match rest.split_first() {
                    Some((name, rest)) => (name.clone(), rest),
                    None => ("main".to_string(), rest),
                };
                let int_args = int_args
                    .iter()
                    .map(|a| {
                        a.parse::<i64>()
                            .with_context(|| format!("not an integer: {a}"))
                    })
                    .collect::<Result<Vec<_>>>()?;
                // Trace points cost even when off (a call that is never made
                // still slows call-heavy code by about a third), so a run
                // that does not trace leaves them out. A recording keeps
                // them, for `ayu replay --trace`.
                let options = codegen::Options {
                    record: record.is_some(),
                    trace: tracing || record.is_some(),
                    lines: sample_file.is_some() || counts,
                    // Each reference added is a call, which is counted.
                    counted: counts,
                    ..codegen::Options::default()
                };
                let wasm = match &built {
                    Some(file) => std::fs::read(file).with_context(|| format!("reading {file}"))?,
                    None if selfhost => {
                        let proved = if verify {
                            Some(Proved::of(input)?)
                        } else {
                            None
                        };
                        build_selfhost(
                            input,
                            options.trace,
                            options.expand,
                            options.record,
                            proved.as_ref().map(|p| p.path.as_path()),
                        )?
                    }
                    None => compile_file(input, options, verify)?,
                };
                match record {
                    None => {
                        ayu::runtime::handle_signals(|| {});
                        ayu::admin::start(true)?;
                        (wasm, name, int_args, None, None)
                    }
                    Some(file) => {
                        let file = file
                            .map(PathBuf::from)
                            .unwrap_or_else(|| Path::new(input).with_extension("ayurec"));
                        let header = ayu::replay::Header {
                            wasm: wasm.clone(),
                            entry: name.clone(),
                            args: int_args.clone(),
                            debug,
                            hash_seed,
                        };
                        // How much of each file read in pieces it keeps
                        // (SPEC §12.5, `[record]`).
                        let max_blob = ayu::replay::max_blob_of(Path::new(input))
                            .map_err(|e| anyhow::anyhow!(e))?;
                        let mut r = ayu::replay::Replay::record(&file, &header)
                            .with_context(|| format!("writing {}", file.display()))?;
                        r.set_max_blob(max_blob);
                        let r = std::sync::Arc::new(r);
                        ayu::replay::Replay::keep_flushed(&r);
                        // A signal that ends the run at once keeps what was recorded.
                        let (on_stop, shown) = (r.clone(), file.display().to_string());
                        ayu::runtime::handle_signals(move || {
                            on_stop.flush();
                            eprintln!(
                                "\nrecording: stopped; {} events written to {shown}; `ayu replay {shown}` runs it again up to here",
                                on_stop.events()
                            );
                        });
                        // The probes are the host's, not the program's
                        // behaviour; a readiness check would run Ayu code
                        // outside the recording, so it is left out.
                        ayu::admin::start(false)?;
                        (wasm, name, int_args, Some(r), Some(file))
                    }
                }
            };
            // A `main` that returns a `Result` runs through the function
            // that makes its exit status (SPEC §6.1).
            let ends = ayu::entry::Ends::of_module(&wasm);
            let name = ayu::entry::entry(name.as_str(), ends);
            let options = ayu::runtime::RunOptions {
                echo: true,
                trace: tracing,
                perf_map,
                seed: None,
                path: None,
                replay: replay.clone(),
                args: std::sync::Arc::new(program_args),
                listening: None,
                why: None,
                virtual_time: false,
                skip_scales: false,
                choices: None,
                case: None,
                max_work: None,
                debug,
                hash_seed,
                // A module with threads runs on greent (SPEC §8.4), unless
                // AYU_RUNTIME=threads, or the run records or traces.
                greent: ayu::runtime::greent_selected()?,
                mutant: None,
            };
            if perf_map {
                eprintln!(
                    "perf map: /tmp/perf-{}.map names the compiled Ayu functions for perf, samply and eBPF profilers",
                    std::process::id()
                );
            }
            let ran = match &sample_file {
                Some(file) => {
                    let sources = ayu::hot_lines::Sources::load(Path::new(input));
                    run_sampled(&wasm, name, &int_args, options, &sources, file)?
                }
                None if counts => {
                    let sources = ayu::hot_lines::Sources::load(Path::new(input));
                    let (wasm, lines) = ayu::counts::counting(&wasm, &sources)
                        .context("--counts cannot read this module")?;
                    let ran = ayu::runtime::run_with(&wasm, name, &int_args, options);
                    eprint!("{}", ayu::counts::table(&sources, &lines));
                    ran
                }
                None => ayu::runtime::run_with(&wasm, name, &int_args, options),
            };
            let (result, host, failure) = match ran {
                Ok((result, host)) => (result, host, None),
                Err(e) => {
                    // A failure still has a trace worth writing out.
                    let f = e.downcast::<ayu::runtime::Failure>()?;
                    (None, f.host, Some(f.message))
                }
            };
            if ayu::web::is_app(&wasm) {
                eprintln!(
                    "{input} is a web app: its page is drawn only in a browser. Build it with `ayu build {input} --target web`; `ayu test` runs its logic here"
                );
            }
            // `main`'s exit status; another function's result is shown.
            let status = match ayu::entry::status(name, ends, result) {
                Some(Ok(status)) => status,
                Some(Err(e)) if failure.is_none() => bail!("{e}"),
                Some(Err(_)) => 0,
                None => {
                    if let Some(v) = result {
                        println!("=> {v}");
                    }
                    0
                }
            };
            let mut failure = failure;
            if let Some(r) = &replay {
                if let Some(file) = &record_file {
                    r.finish();
                    eprintln!(
                        "recording: {} events written to {}; `ayu replay {}` runs it again exactly",
                        r.events(),
                        file.display(),
                        file.display()
                    );
                } else if failure
                    .as_deref()
                    .is_some_and(|m| m.contains(ayu::replay::END))
                {
                    failure = None;
                    eprintln!("replay: {} ({} events)", ayu::replay::END, r.events());
                } else if failure.is_none() {
                    eprintln!(
                        "replay: {} events replayed; the run matched the recording",
                        r.events()
                    );
                }
            }
            if let Some(rec) = &host.trace {
                let sites = ayu::runtime::sites(&wasm);
                let spans = ayu::trace::all_spans(rec, &sites, rec.now(), failure.as_deref());
                if let Some(file) = &trace_file {
                    std::fs::write(file, ayu::trace::chrome_json(&spans, input))
                        .with_context(|| format!("writing {file}"))?;
                    eprintln!(
                        "trace: {} spans written to {file} (open it at https://ui.perfetto.dev)",
                        spans.len()
                    );
                }
                if let Some(file) = &profile_file {
                    let profile = ayu::trace::profile(&spans);
                    eprint!("{}", profile.table);
                    std::fs::write(file, profile.folded)
                        .with_context(|| format!("writing {file}"))?;
                    eprintln!("folded stacks written to {file} (for flame graph tools)");
                    if !replaying {
                        eprint!("{}", perf_hints(Path::new(input), &spans));
                    }
                }
                if let Some(url) = &otlp {
                    let service = std::env::var("OTEL_SERVICE_NAME").unwrap_or_else(|_| {
                        Path::new(input)
                            .file_stem()
                            .map_or("ayu".into(), |s| s.to_string_lossy().into_owned())
                    });
                    let otel =
                        ayu::semconv::Otel::of_module(&wasm).map_err(|e| anyhow::anyhow!(e))?;
                    let body = ayu::trace::otlp_json(
                        &spans,
                        &service,
                        input,
                        rec.start_unix_nanos,
                        rec.seed,
                        otel,
                    );
                    ayu::trace::export_otlp(url, &body)?;
                    eprintln!("trace: {} spans exported to {url}", spans.len());
                }
            }
            if let Some(msg) = failure {
                bail!("{msg}");
            }
            exit_with(ayu::runtime::stopped_status().unwrap_or(status));
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

/// `ayu replay <recording> --list`, and a counterfactual replay: `ayu replay
/// <recording> --override <selector>=<value> --inject <selector>=<fault>`
/// (see [`ayu::counterfactual`]).
fn counterfactual(args: &[String]) -> Result<()> {
    use ayu::counterfactual::Change;
    let mut changes = Vec::new();
    let (mut list, mut json, mut record, mut against) = (false, false, None, None);
    // `--selfhost`: the program `--against` names built by the compiler
    // written in Ayu.
    let mut selfhost = false;
    let mut inputs: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        // `--override sel=value` or `--override=sel=value`.
        let mut value = |flag: &str| -> Result<Option<String>> {
            if a == flag {
                return it
                    .next()
                    .cloned()
                    .map(Some)
                    .with_context(|| format!("{flag} needs a value\n{USAGE}"));
            }
            Ok(a.strip_prefix(&format!("{flag}=")).map(str::to_string))
        };
        if let Some(v) = value("--override")? {
            changes.push(Change::Override(v));
        } else if let Some(v) = value("--inject")? {
            changes.push(Change::Inject(v));
        } else if let Some(v) = value("--record")? {
            record = Some(PathBuf::from(v));
        } else if let Some(v) = value("--against")? {
            against = Some(v);
        } else if a == "--list" {
            list = true;
        } else if a == "--json" {
            json = true;
        } else if a == "--selfhost" {
            selfhost = true;
        } else if a.starts_with("--") {
            bail!("unknown flag or argument {a}\n{USAGE}");
        } else {
            inputs.push(a.clone());
        }
    }
    // Several recordings only against a program: each is replayed on it.
    if inputs.len() > 1 && against.is_none() {
        bail!("unknown flag or argument {}\n{USAGE}", inputs[1]);
    }
    if let Some(program) = &against {
        if list {
            bail!("--list lists the calls that can be changed; it runs nothing\n{USAGE}");
        }
        if record.is_some() && inputs.len() > 1 {
            bail!("--record writes one run: give one recording\n{USAGE}");
        }
        if inputs.is_empty() {
            bail!("{USAGE}");
        }
        return against_program(
            program,
            &inputs,
            &changes,
            record.as_deref(),
            json,
            selfhost,
        );
    }
    if selfhost {
        bail!(
            "--selfhost builds the program --against names: replay a recording against one\n{USAGE}"
        );
    }
    let input = inputs.pop().context(USAGE)?;
    if list {
        if !changes.is_empty() || record.is_some() {
            bail!("--list lists the calls that can be changed; it runs nothing\n{USAGE}");
        }
        let (replay, _) =
            ayu::replay::Replay::load(Path::new(&input)).map_err(|e| anyhow::anyhow!(e))?;
        let calls = replay.calls();
        if json {
            print!("{}", ayu::counterfactual::list_json(&calls));
        } else {
            print!("{}", ayu::counterfactual::list(&calls));
        }
        return Ok(());
    }
    let report = ayu::counterfactual::run(Path::new(&input), &changes, record.as_deref())
        .map_err(|e| anyhow::anyhow!(e))?;
    if let Some(w) = &report.warning {
        eprintln!("{w}");
    }
    if json {
        print!("{}", report.json());
    } else {
        print!("{}", report.text());
    }
    if let Some(file) = &record {
        let how = if report.seen.unmodeled.is_some() {
            "up to where it left the recording"
        } else {
            "exactly"
        };
        eprintln!(
            "recording: the counterfactual run written to {}; `ayu replay {}` runs it again {how}, and `ayu why` explains it",
            file.display(),
            file.display()
        );
    }
    Ok(())
}

/// `ayu replay <recording>... --against <program>`: each recording replayed
/// faithfully, and on `program` built as `ayu run --record` builds it, with
/// the recorded answers and the changes given (SPEC §12.8, "Regression
/// replay"). Nothing real is touched: the program gets only recorded
/// answers. Exits with 1 if one ends otherwise than recorded.
fn against_program(
    program: &str,
    recordings: &[String],
    changes: &[ayu::counterfactual::Change],
    record: Option<&Path>,
    json: bool,
    selfhost: bool,
) -> Result<()> {
    // With the hooks and trace points a recording's module has; a debug
    // recording is replayed in debug mode on the same module.
    let module = if selfhost {
        build_selfhost(program, true, false, true, None)?
    } else {
        let options = codegen::Options {
            record: true,
            trace: true,
            ..codegen::Options::default()
        };
        compile_file(program, options, false)?
    };
    let mut differ = 0;
    for recording in recordings {
        let report = ayu::counterfactual::run_against(
            Path::new(recording),
            changes,
            record,
            Some((program, &module)),
        )
        .map_err(|e| anyhow::anyhow!(e))?;
        if let Some(w) = &report.warning {
            eprintln!("{w}");
        }
        let same = report.same();
        if !same {
            differ += 1;
        }
        if json {
            print!("{}", report.json());
        } else if recordings.len() == 1 || !same {
            print!("{}", report.text());
        } else {
            println!("{recording}: {}", report.summary());
        }
    }
    if !json && recordings.len() > 1 {
        println!(
            "{} recordings against {program}: {} the same, {differ} different",
            recordings.len(),
            recordings.len() - differ
        );
    }
    if differ > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// `ayu why`: replays a recording on the program built with the `ayu:why`
/// hooks, and explains a value from the log they write (see `ayu::why`).
/// `ayu dev [<server>] [--page <page>] [--port N] [--to <host:port>]`.
fn dev(args: &[String]) -> Result<()> {
    let mut opts = ayu::dev::Options {
        server: None,
        page: None,
        port: 3000,
        to: "127.0.0.1:8080".to_string(),
        selfhost: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--page" => opts.page = Some(PathBuf::from(it.next().context(USAGE)?)),
            "--port" => {
                opts.port = it
                    .next()
                    .context(USAGE)?
                    .parse()
                    .context("--port takes a number")?
            }
            "--to" => opts.to = it.next().context(USAGE)?.clone(),
            "--selfhost" => opts.selfhost = true,
            f if f.starts_with("--") => bail!("unknown flag {f}\n{USAGE}"),
            _ if opts.server.is_none() => opts.server = Some(PathBuf::from(a)),
            _ => bail!("{USAGE}"),
        }
    }
    if opts.server.is_none() && opts.page.is_none() {
        bail!("ayu dev runs a server, a page (--page), or both\n{USAGE}");
    }
    ayu::dev::run(opts).map_err(|e| anyhow::anyhow!(e))
}

fn why(args: &[String]) -> Result<()> {
    use ayu::why::{Target, find, tree};
    let mut json = false;
    let mut nth = None;
    let mut depth = 6;
    let mut output = None;
    let mut program = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = |what: &str| -> Result<String> {
            inline
                .clone()
                .or_else(|| it.next().cloned())
                .with_context(|| format!("{flag} needs {what}"))
        };
        let number = |value: Result<String>| -> Result<usize> {
            let v = value?;
            v.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .with_context(|| format!("{flag} needs a number from 1, not {v}"))
        };
        match flag {
            "--json" => json = true,
            "--nth" => nth = Some(number(value("a number"))?),
            "--depth" => depth = number(value("a number"))?,
            "--output" => output = Some(number(value("a number"))?),
            "--program" => program = Some(value("a program")?),
            f if f.starts_with("--") => bail!("unknown flag {f}\n{USAGE}"),
            _ => rest.push(a.as_str()),
        }
    }
    // What to explain, and the programs the recording may be of.
    let (recording, place, candidates) = match (rest.as_slice(), output) {
        ([recording, path], Some(_)) => (
            *recording,
            None,
            vec![program.clone().unwrap_or(path.to_string())],
        ),
        ([recording, place, name], None) => {
            let (file, line) = place
                .rsplit_once(':')
                .and_then(|(f, l)| Some((f, l.parse::<usize>().ok()?)))
                .with_context(|| format!("{place} is not <file>:<line>, such as main.ayu:12"))?;
            // The file is the program, or one file of the package that is
            // its directory.
            let candidates = match &program {
                Some(p) => vec![p.clone()],
                None => {
                    let dir = Path::new(file)
                        .parent()
                        .filter(|d| !d.as_os_str().is_empty());
                    let dir = dir.map_or(".".to_string(), |d| d.display().to_string());
                    vec![file.to_string(), dir]
                }
            };
            (*recording, Some((file, line, name.to_string())), candidates)
        }
        _ => bail!("{USAGE}"),
    };
    let (replay, header) =
        ayu::replay::Replay::load(Path::new(recording)).map_err(|e| anyhow::anyhow!(e))?;
    if let Some(w) = replay.warning(&header) {
        eprintln!("{w}");
    }
    // The program as `ayu run --record` built it: it must be the module in
    // the recording, or the replay would not be of this source.
    let recorded = codegen::Options {
        record: true,
        trace: true,
        ..codegen::Options::default()
    };
    let mut found = None;
    for candidate in &candidates {
        let mut files = Vec::new();
        let Ok(typed) = ayu::check_path(Path::new(candidate), ayu::Mode::Build, &mut files) else {
            continue;
        };
        let Ok(built) = with_limits(candidate, &typed, ayu::generate_with(&typed, recorded)) else {
            continue;
        };
        if built == header.wasm {
            found = Some((typed, files));
            break;
        }
    }
    let Some((mut typed, files)) = found else {
        bail!(
            "{} is not the program recorded in {recording}: it compiles to another module. Was it changed since it was recorded (or recorded with --verify)? Name the program with --program if it is a package",
            candidates.join(" or ")
        );
    };
    // A function of a standard package is one step, as the prelude's are:
    // what it computes inside is not the program's.
    for f in &mut typed.funcs {
        if files
            .get(f.span.file as usize)
            .is_some_and(|p| p.starts_with("<std>"))
        {
            f.prelude = true;
        }
    }
    let wasm = ayu::generate_with(
        &typed,
        codegen::Options {
            why: true,
            ..recorded
        },
    );
    let log = std::sync::Arc::new(
        ayu::why::Log::for_module(&wasm)
            .context("the instrumented module has no ayu:why section")?,
    );
    let options = ayu::runtime::RunOptions {
        replay: Some(std::sync::Arc::new(replay)),
        why: Some(log.clone()),
        debug: header.debug,
        hash_seed: header.hash_seed,
        ..ayu::runtime::RunOptions::default()
    };
    // The run is the recorded one, so it ends as that did; a replay that
    // diverged is the only failure that stops here.
    let ended = match ayu::runtime::run_with(&wasm, &header.entry, &header.args, options) {
        Ok(_) => None,
        Err(e) => {
            let message = e.downcast::<ayu::runtime::Failure>()?.message;
            if message.contains("diverged") {
                bail!("{message}");
            }
            (!message.contains(ayu::replay::END)).then_some(message)
        }
    };
    let events = log.events();
    let target = match &place {
        Some((file, line, name)) => {
            let wanted = std::fs::canonicalize(file).with_context(|| format!("reading {file}"))?;
            let index = files
                .iter()
                .position(|f| std::fs::canonicalize(f).is_ok_and(|f| f == wanted))
                .with_context(|| format!("{file} is not a file of the recorded program"))?;
            Target::Var {
                file: index as u32,
                line: *line,
                name: name.clone(),
                nth,
            }
        }
        None => Target::Output(output.unwrap_or(1)),
    };
    let (root, index, count) =
        find(&log.sites, &events, &target).map_err(|e| anyhow::anyhow!("{e}"))?;
    let sources = ayu::why::Sources {
        names: files.iter().map(|f| f.display().to_string()).collect(),
        lines: files
            .iter()
            .map(|f| {
                std::fs::read_to_string(f)
                    .unwrap_or_default()
                    .lines()
                    .map(str::to_string)
                    .collect()
            })
            .collect(),
    };
    let node = tree(&log.sites, &events, root, depth, &sources);
    let value = node.value.clone().unwrap_or_default();
    if json {
        use ayu::json::quote;
        let mut fields = match &place {
            Some((file, line, name)) => format!(
                r#""variable":{},"file":{},"line":{line},"value":{},"nth":{index},"bindings":{count}"#,
                quote(name),
                quote(file),
                quote(&value)
            ),
            None => format!(
                r#""output":{index},"value":{},"outputs":{count}"#,
                quote(&value)
            ),
        };
        if let Some(m) = &ended {
            fields.push_str(&format!(r#","run_failed":{}"#, quote(m)));
        }
        println!("{}", ayu::why::json(&node, &sources, &fields));
    } else {
        let mut header = match &place {
            Some((file, line, name)) => format!(
                "why `{name}` is {value} at {file}:{line} (binding {index} of {count} in the recorded run)"
            ),
            None => format!("why output #{index} is {value} (of {count} lines printed)"),
        };
        if let Some(m) = &ended {
            header.push_str(&format!("\nthe recorded run failed afterwards: {m}"));
        }
        print!("{}", ayu::why::text(&node, &sources, &header));
    }
    Ok(())
}

/// Separates `--flags` from positional arguments.
fn split_flags(args: &[String]) -> (Vec<String>, Vec<String>) {
    args.iter().cloned().partition(|a| a.starts_with("--"))
}

/// Loads and type-checks the program at `input`, a file or a directory.
fn load(input: &str, mode: ayu::Mode) -> Result<ayu::typeck::TProgram> {
    let mut files = Vec::new();
    ayu::check_path(Path::new(input), mode, &mut files)
        .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))
}

/// Prints what `ayu test` found in one program or package, and returns
/// how many of its tests failed.
fn print_test_results(
    input: &str,
    results: &[ayu::runtime::TestResult],
    options: &ayu::runtime::TestOptions,
    json: bool,
) -> usize {
    let failed = results.iter().filter(|r| r.failure.is_some()).count();
    if json {
        // Each line says which program or package it is from.
        let from = format!("{{\"in\":{},", ayu::json::quote(input));
        for r in results {
            println!("{from}{}", &r.to_json()[1..]);
        }
    } else {
        for r in results {
            let ms = r.elapsed.as_secs_f64() * 1000.0;
            let schedules = match (r.complete, options.preemptions) {
                (Some(true), Some(k)) => format!(
                    ", all {} schedule(s) with at most {k} preemption(s)",
                    r.schedules
                ),
                (Some(false), _) => format!(
                    ", stopped after {} schedules: more remain (raise the limit with --explore N)",
                    r.schedules
                ),
                _ if r.schedules > 1 => format!(", {} schedules", r.schedules),
                _ => String::new(),
            };
            let schedules = match &r.generated {
                Some(g) => format!("{schedules}, {} input(s)", g.runs),
                None => schedules,
            };
            match &r.failure {
                None if r.kept => println!("ok    {} (passed before{schedules})", r.name),
                None => println!("ok    {} ({ms:.1}ms{schedules})", r.name),
                Some(msg) => {
                    println!("FAIL  {} ({ms:.1}ms{schedules})", r.name);
                    println!("      {msg}");
                    if let Some(g) = &r.generated {
                        println!("      for {}", g.inputs.join(", "));
                    }
                    if let Some(path) = &r.schedule {
                        println!(
                            "      schedule {path}: `ayu test {input} --schedule {path}` replays it"
                        );
                    }
                    if let Some(seed) = r.seed {
                        println!(
                            "      schedule seed {seed}: `ayu test {input} --seed {seed}` replays it"
                        );
                    }
                    if !r.output.is_empty() {
                        let out: Vec<String> = r.output.iter().map(|v| v.to_string()).collect();
                        println!("      printed: {}", out.join(" "));
                    }
                }
            }
        }
        if results.is_empty() {
            println!("{input}: no tests");
        } else {
            println!(
                "{input}: {} passed, {failed} failed",
                results.len() - failed
            );
        }
    }
    failed
}

/// Whether `ayu run --sample` works here (`runtime::sample`).
const CAN_SAMPLE: bool = cfg!(all(
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
));

type Ran = Result<(Option<i64>, ayu::runtime::Host)>;

/// Runs the program sampled (`ayu run --sample`), and writes what the
/// samples found: the tables on stderr, the stacks in `file`.
#[cfg(all(
    feature = "runner",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
fn run_sampled(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: ayu::runtime::RunOptions,
    sources: &ayu::hot_lines::Sources,
    file: &str,
) -> Result<Ran> {
    let (ran, samples) = ayu::runtime::sample::run(wasm, name, args, options);
    let stacks = &samples.stacks;
    eprint!(
        "{}",
        ayu::hot_lines::table(sources, stacks, samples.outside, samples.lost)
    );
    std::fs::write(file, ayu::hot_lines::folded(sources, stacks))
        .with_context(|| format!("writing {file}"))?;
    eprintln!("folded stacks written to {file} (for flame graph tools)");
    Ok(ran)
}

#[cfg(not(all(
    feature = "runner",
    any(target_os = "macos", target_os = "linux"),
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
fn run_sampled(
    wasm: &[u8],
    name: &str,
    args: &[i64],
    options: ayu::runtime::RunOptions,
    _: &ayu::hot_lines::Sources,
    _: &str,
) -> Result<Ran> {
    Ok(ayu::runtime::run_with(wasm, name, args, options))
}

/// [`load`] for a program about to be compiled: the checks of the standard
/// packages that the verifier proves are left out (`ayu::std_proofs`).
fn load_to_compile(input: &str, mode: ayu::Mode) -> Result<ayu::typeck::TProgram> {
    let mut files = Vec::new();
    ayu::check_path_with(Path::new(input), mode, &mut files, |p| {
        ayu::std_proofs::apply(p);
    })
    .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))
}

/// Runs the model command `cmd` (with `sh -c`), the prompt on stdin;
/// returns what it prints.
fn run_model(cmd: &str, prompt: &str) -> Result<String, String> {
    use std::io::Write;
    let mut child = std::process::Command::new("sh")
        .args(["-c", cmd])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("running `{cmd}`: {e}"))?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(prompt.as_bytes())
        .map_err(|e| format!("writing to `{cmd}`: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("running `{cmd}`: {e}"))?;
    if !out.status.success() {
        return Err(format!("`{cmd}` failed ({})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Compiles the program at `path`. With `verify`, the contract checks that
/// `ayu check --verify` proves are left out.
/// `ayu build --selfhost` and `ayu run --selfhost`: `input` built by the compiler written in Ayu
/// (`src/selfhost.rs`), which this one builds the first time, and which
/// runs as `ayu run` runs a program, in release mode. With `record`, for a
/// recording: with its hooks, and with what the program makes a `Secret` or
/// a `PII` sealed in it (`selfhost/codegen/sealed.ayu`). With `deploy`,
/// its trace points are those of a module to deploy (`Options::expand`).
fn build_selfhost(
    input: &str,
    trace: bool,
    deploy: bool,
    record: bool,
    proved: Option<&Path>,
) -> Result<Vec<u8>> {
    let mut flags = vec!["--ends".to_string()];
    if trace {
        flags.push("--trace".to_string());
    }
    if deploy {
        flags.push("--expand".to_string());
    }
    if record {
        flags.push("--record".to_string());
    }
    if let Some(p) = proved {
        flags.push(format!("--proved={}", p.display()));
    }
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let printed = run_selfhost(input, &flags)?;
    let (ends, printed) = ayu::selfhost::ends_of(&printed).map_err(|e| selfhost_error(input, e))?;
    let wasm = ayu::selfhost::module_of(printed).map_err(|e| selfhost_error(input, e))?;
    selfhost_limits(input, ends, wasm)
}

/// `ayu bench --selfhost`: the benches of `input` built by the compiler
/// written in Ayu, as [`ayu::generate_benches`] builds them here, or with
/// trace points (`trace`) for a trace of one round, as [`ayu::generate`].
fn build_selfhost_benches(input: &str, trace: bool) -> Result<Vec<u8>> {
    let mut flags = vec!["--ends", "--benches"];
    if trace {
        flags.push("--trace");
    }
    let printed = run_selfhost(input, &flags)?;
    let (_, printed) = ayu::selfhost::ends_of(&printed).map_err(|e| selfhost_error(input, e))?;
    ayu::selfhost::module_of(printed).map_err(|e| selfhost_error(input, e))
}

/// `ayu test --selfhost`: the tests of `path` (a program or a package)
/// built by the compiler written in Ayu, as [`ayu::generate_tests`] builds
/// them here: with trace points, and run by the host's scheduler.
fn build_selfhost_tests(path: &Path) -> Result<Vec<u8>> {
    let input = path.to_string_lossy();
    let printed = run_selfhost(&input, &["--ends", "--tests", "--trace"])?;
    let (_, printed) = ayu::selfhost::ends_of(&printed).map_err(|e| selfhost_error(&input, e))?;
    ayu::selfhost::module_of(printed).map_err(|e| selfhost_error(&input, e))
}

/// `ayu build --selfhost --target web`: the module of the page, smaller,
/// and with `debug` with the count of what it copies; whether its app is
/// lean, and what the build says of its page. Updated by code of its own
/// unless not `updates` (`--vdom`).
fn build_selfhost_page(
    input: &str,
    updates: bool,
    debug: bool,
    proved: Option<&Path>,
) -> Result<(Vec<u8>, bool, Option<String>)> {
    let mut flags = vec!["--compact".to_string(), "--ends".to_string()];
    if debug {
        flags.push("--count-copies".to_string());
    }
    if updates {
        flags.push("--page".to_string());
    }
    if let Some(p) = proved {
        flags.push(format!("--proved={}", p.display()));
    }
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let printed = run_selfhost(input, &flags)?;
    let (ends, printed) = ayu::selfhost::ends_of(&printed).map_err(|e| selfhost_error(input, e))?;
    let (wasm, lean, report) = if updates {
        ayu::selfhost::page_of(printed)
    } else {
        ayu::selfhost::module_of(printed).map(|m| (m, false, None))
    }
    .map_err(|e| selfhost_error(input, e))?;
    // (A page that uses threads is not built for the web: `web::check`
    // says so, as of this compiler's.)
    Ok((selfhost_limits(input, ends, wasm)?, lean, report))
}

/// The checks of a program's own that this compiler's verifier proves
/// (`ayu build --selfhost --verify`), in a file for the Ayu compiler to
/// read (`std_proofs::program_proved`); removed when dropped.
struct Proved {
    path: PathBuf,
}

impl Proved {
    /// What is proved of a page (`--target web`): of the program as it is
    /// built for one, updated by code of its own unless `--vdom`, so that
    /// each check is counted where both compilers write it.
    fn of_page(input: &str, updates: bool) -> Result<Proved> {
        ayu::updates::derive_pages(updates);
        let proved = Proved::of(input);
        ayu::updates::derive_pages(false);
        proved
    }

    fn of(input: &str) -> Result<Proved> {
        let mut files = Vec::new();
        let mut outcome = Ok(String::new());
        let mut counts = (0, 0, 0);
        ayu::check_path_with(Path::new(input), ayu::Mode::Build, &mut files, |p| {
            outcome = ayu::verify::verify_program(p).map(|(goals, _)| {
                let listed = ayu::std_proofs::program_proved(p, &goals);
                // (What this compiler would leave out, to say how many.)
                counts = ayu::verify::erase_proved(p, &goals);
                listed
            });
        })
        .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
        let listed = outcome.map_err(|e| anyhow::anyhow!(e))?;
        let (erased, all, overflow) = counts;
        eprintln!(
            "verify: {erased} of {all} contract check(s) and {overflow} overflow check(s) proved (`ayu check --verify {input}` lists the rest); the Ayu compiler leaves out those of the program's own functions"
        );
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ayu-proved-{}-{n}.txt", std::process::id()));
        std::fs::write(&path, listed).with_context(|| format!("writing {}", path.display()))?;
        Ok(Proved { path })
    }
}

impl Drop for Proved {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the Ayu compiler printed for `input` when run with `flags`.
fn run_selfhost(input: &str, flags: &[&str]) -> Result<String> {
    let home = ayu::module::Fetcher::from_env().home;
    let (dir, built) = ayu::selfhost::directory(&home).map_err(|e| anyhow::anyhow!(e))?;
    let compiler = dir.join(ayu::selfhost::BUILT);
    if !built {
        eprintln!("selfhost: building the compiler written in Ayu, once");
        let source = dir.join(ayu::selfhost::COMPILER);
        let wasm = compile_file(
            &source.to_string_lossy(),
            codegen::Options {
                trace: false,
                ..codegen::Options::default()
            },
            false,
        )?;
        // Written beside it, then moved: another build may be reading it.
        let tmp = dir.join(format!("{}.{}", ayu::selfhost::BUILT, std::process::id()));
        std::fs::write(&tmp, wasm).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, &compiler)
            .with_context(|| format!("writing {}", compiler.display()))?;
    }
    let program = std::fs::canonicalize(input).with_context(|| format!("reading {input}"))?;
    let wasm =
        std::fs::read(&compiler).with_context(|| format!("reading {}", compiler.display()))?;
    let mut args: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
    args.push(program.to_string_lossy().into_owned());
    let ends = ayu::entry::Ends::of_module(&wasm);
    let name = ayu::entry::entry("main", ends);
    let options = ayu::runtime::RunOptions {
        args: std::sync::Arc::new(args),
        hash_seed: Some(ayu::runtime::run_hash_seed()?),
        ..ayu::runtime::RunOptions::default()
    };
    // Run here, as `ayu run --release` would run it in its directory, which
    // the paths it reads (`src/std/...`) start from: a process of its own
    // took as long to start as a small program takes to build.
    let here = std::env::current_dir().context("reading the current directory")?;
    std::env::set_current_dir(&dir).with_context(|| format!("entering {}", dir.display()))?;
    let ran = ayu::runtime::run_with(&wasm, name, &[], options);
    std::env::set_current_dir(&here).with_context(|| format!("entering {}", here.display()))?;
    let (result, host) = match ran {
        Ok(ran) => ran,
        Err(e) => match e.downcast::<ayu::runtime::Failure>() {
            Ok(f) => {
                show_stderr(&f.host);
                bail!("the compiler written in Ayu stopped: {}", f.message)
            }
            Err(e) => return Err(e.context("running the compiler written in Ayu")),
        },
    };
    show_stderr(&host);
    match ayu::entry::status(name, ends, result) {
        Some(Ok(0)) | None => {}
        Some(Ok(status)) => bail!("the compiler written in Ayu stopped (exit status: {status})"),
        Some(Err(e)) => bail!("the compiler written in Ayu stopped: {e}"),
    }
    let mut out = String::new();
    for v in &host.output {
        if let ayu::runtime::Value::Str(s) = v {
            out.push_str(s);
            out.push('\n');
        }
    }
    Ok(out)
}

/// What a run of the Ayu compiler wrote on standard error, written there.
fn show_stderr(host: &ayu::runtime::Host) {
    for v in &host.output {
        if let ayu::runtime::Value::Stderr(s) = v {
            eprintln!("{s}");
        }
    }
}

/// An error that the Ayu compiler printed, at its place in `input`: its
/// errors are `error <line>:<col>: ...`, as this one's are.
fn selfhost_error(input: &str, e: String) -> anyhow::Error {
    match e.strip_prefix("error ") {
        Some(at) if at.starts_with(|c: char| c.is_ascii_digit()) => anyhow::anyhow!("{input}:{at}"),
        _ => anyhow::anyhow!("{input}: {e}"),
    }
}

/// The Ayu compiler's module with what it says to the host besides its
/// code: the limits of the program's `ayu.toml`, which the host holds it
/// to, the standards it writes and how `main` ends (`ends`, as the Ayu
/// compiler said). The Ayu compiler does not write those, so this one does:
/// a module without them would run with no limits. The limits are read from
/// `ayu.toml` here; only where a module has lists of its own is the program
/// checked here too, for which function is whose.
fn selfhost_limits(input: &str, ends: Option<ayu::entry::Ends>, wasm: Vec<u8>) -> Result<Vec<u8>> {
    ayu::owners::embed_limits_with(Path::new(input), ends, wasm, |deps| {
        let program = load_to_compile(input, ayu::Mode::Build).map_err(|e| format!("{e:#}"))?;
        Ok(ayu::owners::section(&program, deps))
    })
    .map_err(|e| anyhow::anyhow!(e))
}

/// Writes the page `wasm` of `input` to `output` (`ayu build --target
/// web`): without its functions' names and with its files compressed beside
/// them unless `debug`, with the runtime of a lean app if `lean`, and what
/// the build says of its page.
fn write_page(
    input: &str,
    output: &Path,
    wasm: Vec<u8>,
    debug: bool,
    lean: bool,
    report: Option<String>,
) -> Result<()> {
    ayu::web::check(&wasm).map_err(|e| anyhow::anyhow!("{input}: {e}"))?;
    let name = page_name(input);
    let wasm = if debug {
        wasm
    } else {
        let wasm = ayu::coalesce::page_code_shortened(&ayu::web::without_names(&wasm));
        ayu::prune::same_functions_merged(&wasm)
    };
    ayu::updates::derive_pages(false);
    let (site, sheets, scripts) = around_page(input)?;
    let files = ayu::web::write(output, &name, &wasm, lean, &site, &sheets, &scripts)
        .map_err(|e| anyhow::anyhow!(e))?;
    ayu::web::compress(output, &files, debug)
        .with_context(|| format!("compressing the files in {}", output.display()))?;
    // What the compiler worked out of the page's updates (SPEC §10.4), for
    // tests and agents.
    if let Some(report) = report {
        std::fs::write(output.join("updates.json"), report)
            .with_context(|| format!("writing {}/updates.json", output.display()))?;
    }
    eprintln!(
        "web: {}/index.html runs `main`; serve the directory (e.g. `python3 -m http.server -d {}`) and open it",
        output.display(),
        output.display()
    );
    Ok(())
}

/// [`write_page`] with the module and the runtime of the page built in
/// `built`: only what is around them is written again.
fn write_page_around(input: &str, output: &Path, built: &Path) -> Result<()> {
    let (site, sheets, scripts) = around_page(input)?;
    ayu::web::write_around(output, built, &page_name(input), &site, &sheets, &scripts)
        .map_err(|e| anyhow::anyhow!(e))
}

/// What the files of the page that `input` builds are named.
fn page_name(input: &str) -> String {
    Path::new(input)
        .file_stem()
        .map_or("main".into(), |s| s.to_string_lossy().into_owned())
}

/// What goes around the module of the page that `input` builds: what
/// `ayu.toml` says of it, its CSS and its JavaScript.
fn around_page(input: &str) -> Result<(ayu::web::Site, ayu::styles::Sheets, ayu::js::Scripts)> {
    let input = Path::new(input);
    let site = ayu::web::Site::of_program(input).map_err(|e| anyhow::anyhow!(e))?;
    // (Gathered as the program was compiled, where this compiler did.)
    let given = ayu::package::last_given()
        .map_or_else(|| ayu::package::page_given(input), Ok)
        .map_err(|e| anyhow::anyhow!(e))?;
    let sheets = ayu::styles::sheets(input, &given, site.style_path().as_deref())
        .map_err(|e| anyhow::anyhow!(e))?;
    let site = site.with_head(given.head.clone(), |at| {
        match given.files.get(at.file as usize) {
            Some(file) => format!("{}:{}:{}", file.display(), at.line, at.col),
            None => format!("{}:{}", at.line, at.col),
        }
    });
    for (sheet, line, name) in &sheets.missing {
        eprintln!("warning: {sheet}:{line}: {name:?} is not there, and the page goes without it");
    }
    let scripts = ayu::js::Scripts::of(input, &given.modules).map_err(|e| anyhow::anyhow!(e))?;
    Ok((site, sheets, scripts))
}

fn compile_file(path: &str, options: codegen::Options, verify: bool) -> Result<Vec<u8>> {
    Ok(compile_file_each(path, &[options], verify)?.remove(0))
}

/// [`compile_file`] for each of `options`: one program, checked (and
/// verified) once, as that many modules.
fn compile_file_each(
    path: &str,
    options: &[codegen::Options],
    verify: bool,
) -> Result<Vec<Vec<u8>>> {
    // Where no module made here keeps a span for every function, small
    // structs are kept as their fields, which expands small functions. (Not
    // in a page, whose size counts: it makes more types of function.)
    let split = options
        .iter()
        .all(|o| !o.why && !o.page && (!o.trace || o.expand));
    let program = if verify {
        let mut files = Vec::new();
        let mut outcome = Ok((0, 0, 0));
        let program = ayu::check_path_with(Path::new(path), ayu::Mode::Build, &mut files, |p| {
            outcome = ayu::verify::verify_program(p)
                .map(|(goals, _)| ayu::verify::erase_proved(p, &goals));
            // The standard packages' functions it does not reach are not
            // verified here; the list proved them.
            ayu::std_proofs::apply(p);
            if split {
                ayu::small_structs::split(p);
            }
        })
        .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?;
        let (erased, all, overflow) = outcome.map_err(|e| anyhow::anyhow!(e))?;
        eprintln!(
            "verify: {erased} of {all} contract check(s) and {overflow} overflow check(s) proved and left out (`ayu check --verify {path}` lists the rest)"
        );
        program
    } else {
        let mut files = Vec::new();
        ayu::check_path_with(Path::new(path), ayu::Mode::Build, &mut files, |p| {
            ayu::std_proofs::apply(p);
            if split {
                ayu::small_structs::split(p);
            }
        })
        .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))?
    };
    for h in &program.holes {
        eprintln!(
            "warning: {path}:{}:{}: unfinished hole ?{} (the program stops if it is reached; see `ayu check {path}`)",
            h.span.line, h.span.col, h.name
        );
    }
    options
        .iter()
        .map(|o| with_limits(path, &program, ayu::generate_with(&program, *o)))
        .collect()
}

/// The module with the `[net]` and the `[fs]` of the program's `ayu.toml`
/// in it, if it has them, with each listed module's own lists: what
/// carries the limits to `ayu run`, an executable and a replay (SPEC
/// §12.5).
fn with_limits(path: &str, program: &ayu::typeck::TProgram, wasm: Vec<u8>) -> Result<Vec<u8>> {
    ayu::owners::embed_limits(Path::new(path), program, wasm).map_err(|e| anyhow::anyhow!(e))
}

/// The database and the URL an argument after `--db` gives: `<url>`, whose
/// database has no name, or `name=<url>`. `None` for another argument.
fn database_url(arg: &str) -> Option<(&str, &str)> {
    match arg.split_once('=') {
        Some((name, url)) if ayu::derive::is_database_name(name) => Some((name, url)),
        _ if arg.contains("://") => Some(("", arg)),
        _ => None,
    }
}

/// What its databases say of `program`, which is the file or the directory
/// `input` (`ayu check --db`): those at `urls`, and the others at the URLs of
/// their environment variables. An `Err` is why one was not asked.
fn db_report(
    program: &ayu::typeck::TProgram,
    input: &str,
    urls: &ayu::dbcheck::Urls,
) -> Result<ayu::dbcheck::Report, String> {
    let mut files = Vec::new();
    let ast = ayu::package::load(Path::new(input), &mut files)
        .map_err(|e| ayu::package::describe(&files, &e))?;
    ayu::dbcheck::check(program, &ast, urls, &|name| std::env::var(name).ok())
}

/// The .ayu files at `path`: the file itself, or those in the directory and
/// below it, leaving out hidden directories and `target`.
/// Prints each contract goal and what became of it; returns how many might fail.
fn report_goals(files: &[PathBuf], goals: &[ayu::verify::Goal]) -> usize {
    use ayu::verify::Outcome;
    let mut failed = 0;
    let mut overflow = 0;
    for g in goals {
        if g.overflow && g.outcome == Outcome::Proved {
            overflow += 1;
            continue;
        }
        let at = match files.get(g.span.file as usize) {
            Some(f) => format!("{}:{}:{}", f.display(), g.span.line, g.span.col),
            None => format!("{}:{}", g.span.line, g.span.col),
        };
        if matches!(g.outcome, Outcome::Refuted(_)) {
            failed += 1;
        }
        println!("{at}: {}", g.describe());
    }
    if overflow > 0 {
        println!("proved: {overflow} operation(s) do not overflow");
    }
    failed
}

/// Whether git knows `rev` as a commit of the repository here.
fn is_commit(rev: &str) -> bool {
    std::process::Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Sends what the benches of `program` measured to the OTLP metrics
/// endpoint `url` (`ayu::runtime::bench_metrics_json`). A failure to send
/// is said, and does not fail the command; it does not show the endpoint,
/// which may hold a password.
fn export_bench_metrics(url: &str, program: &Path, results: &[ayu::runtime::BenchResult]) {
    let service = bench_service(program);
    let otel = bench_otel(program);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let body = ayu::runtime::bench_metrics_json(results, &service, now, otel);
    if ayu::trace::export_otlp(url, &body).is_err() {
        eprintln!(
            "warning: the benches' metrics could not be sent to the OTLP endpoint (OTEL_EXPORTER_OTLP_ENDPOINT)"
        );
    }
}

/// Sends one traced round of each bench that ran (`ayu::runtime::trace_benches`)
/// to the OTLP traces endpoint `url`. A failure to send is said, without
/// the endpoint, and does not fail the command.
fn export_bench_trace(
    url: &str,
    program: &Path,
    traced: &[u8],
    results: &[ayu::runtime::BenchResult],
    seed: Option<u64>,
) {
    let runs = match ayu::runtime::trace_benches(traced, results, seed) {
        Ok(runs) if !runs.is_empty() => runs,
        _ => return,
    };
    let trace_seed =
        std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), 0u8);
    let body = ayu::trace::otlp_bench_json(
        &bench_service(program),
        &program.display().to_string(),
        &runs,
        trace_seed,
        bench_otel(program),
    );
    if ayu::trace::export_otlp(url, &body).is_err() {
        eprintln!(
            "warning: the benches' traced round could not be sent to the OTLP endpoint (OTEL_EXPORTER_OTLP_ENDPOINT)"
        );
    }
}

/// The service a bench export is `OTEL_SERVICE_NAME`, or the program's
/// file name.
fn bench_service(program: &Path) -> String {
    std::env::var("OTEL_SERVICE_NAME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            program
                .file_stem()
                .map_or("ayu".into(), |s| s.to_string_lossy().into_owned())
        })
}

/// The conventions of the program's `ayu.toml`, as a build of it writes.
fn bench_otel(program: &Path) -> ayu::semconv::Otel {
    ayu::semconv::of_program(program).map_or_else(|_| Default::default(), |(o, _)| o)
}

/// Sends what the tests of the package at `path` did to the OTLP endpoint
/// `url`, as one trace (`ayu::trace::otlp_test_json`), if any test ran.
/// A failure to send is said, and does not fail the tests; it does not
/// show the endpoint, which may hold a password.
fn export_test_traces(url: &str, path: &Path, results: &[ayu::runtime::TestResult], seed: u64) {
    let runs: Vec<ayu::trace::TestRun> = results
        .iter()
        .flat_map(|r| r.traces.iter().cloned())
        .collect();
    if runs.is_empty() {
        return;
    }
    // The package as `ayu test` names it; the directory it is run in by
    // the directory's name.
    let suite = match path.display().to_string() {
        s if s == "." || s.is_empty() => std::fs::canonicalize(path)
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or(s),
        s => s,
    };
    // Each package is a trace of its own.
    let seed = std::hash::BuildHasher::hash_one(
        &std::hash::BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default(),
        (seed, &suite),
    );
    let service = std::env::var("OTEL_SERVICE_NAME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ayu test".to_string());
    // What the project's `ayu.toml` names, as a build of it writes.
    let otel = ayu::semconv::of_program(path).map_or_else(|_| Default::default(), |(o, _)| o);
    let body = ayu::trace::otlp_test_json(&service, &suite, &runs, seed, otel);
    if ayu::trace::export_otlp(url, &body).is_err() {
        eprintln!(
            "warning: {suite}: the tests' spans could not be sent to the OTLP endpoint (OTEL_EXPORTER_OTLP_ENDPOINT)"
        );
    }
}

/// `ayu test --mutate`: the mutants of the packages' code (`src/mutate.rs`),
/// all built into one program, each tried with the tests it reaches. With `in_diff`, only
/// the mutants on lines changed since that revision. It reports; the tests
/// failing on the code as it is is the only failure.
fn mutate_tests(
    units: &[ayu::testplan::Unit],
    options: &ayu::runtime::TestOptions,
    json: bool,
    in_diff: Option<&str>,
) -> Result<()> {
    use ayu::mutate::Outcome;
    let mut totals = [0usize; 4];
    let mut found = Vec::new();
    let mut broken = false;
    for unit in units {
        let input = unit.path.display().to_string();
        // The changed lines of each file, read once.
        let mut lines: std::collections::HashMap<
            std::path::PathBuf,
            std::collections::HashSet<usize>,
        > = std::collections::HashMap::new();
        if let Some(rev) = in_diff {
            let mut files = Vec::new();
            if ayu::check_path(&unit.path, ayu::Mode::Test, &mut files).is_ok() {
                for file in ayu::mutate::own_files(&unit.path, &files) {
                    let changed = changed_lines(rev, &file)?;
                    lines.insert(file, changed.into_iter().collect());
                }
            }
        }
        let wanted = |s: &ayu::mutate::Site| {
            in_diff.is_none()
                || lines
                    .get(&s.file)
                    .is_some_and(|l| l.contains(&s.mutant.line))
        };
        let tried = match ayu::mutate::try_all(&unit.path, unit.only.clone(), options, wanted) {
            Ok(tried) => tried,
            Err(ayu::mutate::Broken::NotBuilt(e, files)) => {
                eprintln!("error: {}", ayu::package::describe(&files, &e));
                broken = true;
                continue;
            }
            Err(ayu::mutate::Broken::Failing(name)) => {
                eprintln!(
                    "error: {input}: `{name}` fails on the code as it is; mutants are tried on passing tests"
                );
                broken = true;
                continue;
            }
        };
        for (site, outcome) in tried {
            let i = match &outcome {
                Outcome::Killed(_) => 0,
                Outcome::Survived(_) => 1,
                Outcome::Unreached => 2,
                Outcome::NotBuilt => 3,
            };
            totals[i] += 1;
            if matches!(outcome, Outcome::Survived(_) | Outcome::Unreached) {
                found.push((site.file, site.mutant, outcome));
            }
        }
    }
    let change = |m: &ayu::mutate::Mutant| {
        if m.to.is_empty() {
            format!("`{}` left out", m.from)
        } else {
            format!("`{}` as `{}`", m.from, m.to)
        }
    };
    if json {
        let items: Vec<String> = found
            .iter()
            .map(|(file, m, outcome)| {
                let (status, tests) = match outcome {
                    Outcome::Survived(t) => ("survived", t.clone()),
                    _ => ("unreached", Vec::new()),
                };
                let tests: Vec<String> = tests.iter().map(|t| ayu::json::quote(t)).collect();
                format!(
                    "{{\"file\":{},\"line\":{},\"col\":{},\"function\":{},\"from\":{},\"to\":{},\"status\":\"{status}\",\"tests\":[{}]}}",
                    ayu::json::quote(&file.display().to_string()),
                    m.line,
                    m.col,
                    ayu::json::quote(&m.function),
                    ayu::json::quote(m.from),
                    ayu::json::quote(m.to),
                    tests.join(",")
                )
            })
            .collect();
        println!(
            "{{\"killed\":{},\"survived\":{},\"unreached\":{},\"not_built\":{},\"mutants\":[{}]}}",
            totals[0],
            totals[1],
            totals[2],
            totals[3],
            items.join(",")
        );
    } else {
        for (file, m, outcome) in &found {
            let what = match outcome {
                Outcome::Survived(tests) if tests.len() <= 3 => {
                    format!("no test failed (ran {})", tests.join(", "))
                }
                Outcome::Survived(tests) => format!("no test failed ({} ran)", tests.len()),
                _ => "no test reaches it".to_string(),
            };
            println!(
                "{}:{}:{}: in {}: {}: {what}",
                file.display(),
                m.line,
                m.col,
                m.function,
                change(m)
            );
        }
        let tried = totals[0] + totals[1];
        let score = (totals[0] * 100)
            .checked_div(tried)
            .map(|p| format!(" ({p}% caught)"))
            .unwrap_or_default();
        println!(
            "{} mutants: {} caught, {} not caught, {} reached by no test, {} did not compile{score}",
            totals.iter().sum::<usize>(),
            totals[0],
            totals[1],
            totals[2],
            totals[3]
        );
    }
    if broken {
        std::process::exit(1);
    }
    Ok(())
}

/// The lines of `file` that differ from revision `rev`'s, by number.
fn changed_lines(rev: &str, file: &Path) -> Result<std::collections::HashSet<usize>> {
    let out = std::process::Command::new("git")
        .args(["diff", "--no-ext-diff", "--unified=0", rev, "--"])
        .arg(file)
        .output()
        .context("running git")?;
    if !out.status.success() {
        bail!("--in-diff compares with a git revision, and git could not");
    }
    let mut lines = std::collections::HashSet::new();
    // A file git does not track is new: all of it.
    let tracked = std::process::Command::new("git")
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(file)
        .output()
        .is_ok_and(|o| o.status.success());
    if !tracked {
        let n = ayu::sources::read(file)
            .map(|t| t.lines().count())
            .unwrap_or(0);
        return Ok((1..=n).collect());
    }
    for hunk in String::from_utf8_lossy(&out.stdout).lines() {
        // `@@ -a,b +c,d @@`: lines c to c + d - 1 are the new ones.
        let Some(new) = hunk
            .strip_prefix("@@ ")
            .and_then(|h| h.split(' ').nth(1))
            .and_then(|n| n.strip_prefix('+'))
        else {
            continue;
        };
        let (start, count) = match new.split_once(',') {
            Some((s, c)) => (s.parse().unwrap_or(0), c.parse().unwrap_or(0)),
            None => (new.parse().unwrap_or(0), 1),
        };
        lines.extend(start..start + count);
    }
    Ok(lines)
}

/// What `ayu test --affected` compares with when given no revision: where
/// this branch left `origin/main` (or `main`).
fn default_base() -> Result<String> {
    for main in ["origin/main", "main"] {
        let out = std::process::Command::new("git")
            .args(["merge-base", "HEAD", main])
            .output()
            .context("running git")?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
        }
    }
    bail!("a revision to compare with is needed: neither origin/main nor main is there")
}

/// The version `ayu test --affected` compares with.
struct Before {
    tree: GitTree,
    /// The repository's root here.
    root: PathBuf,
    rev: String,
}

impl Before {
    fn extract(rev: &str) -> Result<Before> {
        let out = std::process::Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .context("running git")?;
        if !out.status.success() {
            bail!("--affected compares with a git revision, and this is not in a git repository");
        }
        let root = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let root = root.canonicalize().unwrap_or(root);
        Ok(Before {
            tree: GitTree::extract(rev)?,
            root,
            rev: rev.to_string(),
        })
    }

    /// The tests of `path` whose code is the same in this version as in
    /// `wasm`, by name: none if the package was not there or did not
    /// compile, and never one that can reach the world outside.
    fn same_tests(&self, path: &Path, wasm: &[u8]) -> std::collections::HashSet<String> {
        let mut same = std::collections::HashSet::new();
        let Some(rel) = path
            .canonicalize()
            .ok()
            .and_then(|p| p.strip_prefix(&self.root).ok().map(Path::to_path_buf))
        else {
            return same;
        };
        let old = self.tree.dir.join(rel);
        if !old.exists() {
            return same;
        }
        let mut files = Vec::new();
        let Ok(program) = ayu::check_path_with(&old, ayu::Mode::Test, &mut files, |p| {
            ayu::std_proofs::apply(p);
        }) else {
            return same;
        };
        let then: std::collections::HashMap<String, [u8; 32]> =
            ayu::runtime::fingerprints(&ayu::generate_tests(&program))
                .into_iter()
                .filter_map(|(n, fp)| Some((n, fp?)))
                .collect();
        for (n, fp) in ayu::runtime::fingerprints(wasm) {
            if fp.is_some() && then.get(&n) == fp.as_ref() {
                same.insert(n);
            }
        }
        same
    }
}

/// A git revision's tree, extracted into a temporary directory, which is
/// removed when it is dropped.
struct GitTree {
    dir: PathBuf,
    /// Where the current directory is, relative to the repository's root.
    prefix: PathBuf,
}

impl GitTree {
    fn extract(rev: &str) -> Result<GitTree> {
        use std::process::{Command, Stdio};
        let git = |args: &[&str]| -> Result<String> {
            let out = Command::new("git")
                .args(args)
                .output()
                .context("running git")?;
            if !out.status.success() {
                bail!(
                    "git {}: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
            Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        };
        let root = git(&["rev-parse", "--show-toplevel"])?;
        let prefix = PathBuf::from(git(&["rev-parse", "--show-prefix"])?);
        git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{tree}}"),
        ])
        .with_context(|| format!("'{rev}' is not a revision of this repository"))?;
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ayu-diff-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let tree = GitTree { dir, prefix };
        let archive = Command::new("git")
            .args(["-C", &root, "archive", "--format=tar", rev])
            .stdout(Stdio::piped())
            .spawn()
            .context("running git archive")?;
        let status = Command::new("tar")
            .args(["-x", "-C"])
            .arg(&tree.dir)
            .stdin(archive.stdout.context("git archive's output")?)
            .status()
            .context("running tar")?;
        if !status.success() {
            bail!("extracting {rev} with git archive and tar failed");
        }
        Ok(tree)
    }

    /// `path`, relative to the current directory, in this tree.
    fn path_of(&self, path: &str) -> PathBuf {
        self.dir.join(&self.prefix).join(path)
    }
}

/// For a standard package's directory or file (`src/std/json`, or
/// `src/std/json/json.ayu`): its name and the directory of all of them
/// (`src/std`), for `ayu diff`, which reads them from each version.
fn std_package_dir(program: &str) -> Option<(String, String)> {
    let mut path = Path::new(program);
    if path.extension().is_some_and(|e| e == "ayu") {
        path = path.parent()?;
    }
    let name = path.file_name()?.to_str()?;
    let std = path.parent()?;
    let is_std = std.file_name().is_some_and(|n| n == "std")
        && std.parent()?.file_name().is_some_and(|n| n == "src");
    (is_std && ayu::package::std_files(&format!("std/{name}")).is_some())
        .then(|| (name.to_string(), std.to_str().unwrap_or("").to_string()))
}

impl Drop for GitTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `ayu compat`: whether the bump between the versions is enough for the
/// changes to their public API (false: exit with 1).
fn compat(args: &[String]) -> Result<bool> {
    use ayu::compat::{self, Bump, Verdict};
    use ayu::module::Version;
    let mut json = false;
    let mut strict = false;
    let mut release = None;
    let mut rest: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--strict" => strict = true,
            "--as" => {
                let v = it.next().context("--as needs a version, such as v1.2.0")?;
                release = Some(
                    Version::parse(v).with_context(|| format!("--as {v}: not a version vX.Y.Z"))?,
                );
            }
            f if f.starts_with("--") => bail!("unknown flag {f}\n{USAGE}"),
            r => rest.push(r),
        }
    }
    // [<old-rev> [<new-rev>]] [<program>]: a program is a path that exists.
    let program = match rest.last() {
        Some(p) if Path::new(p).exists() => rest.pop().unwrap(),
        _ => ".",
    };
    let (old_rev, new_rev) = match rest.as_slice() {
        [] => (latest_tag().unwrap_or_else(|| "HEAD".to_string()), None),
        [old] => (old.to_string(), None),
        [old, new] => (old.to_string(), Some(new.to_string())),
        _ => bail!("{USAGE}"),
    };
    let old_tree = GitTree::extract(&old_rev)?;
    let new_tree = new_rev.as_deref().map(GitTree::extract).transpose()?;
    // A standard package is read with the standard packages of its version.
    let std = std_package_dir(program);
    let load_at = |root: Option<&GitTree>| -> Result<compat::Version> {
        let at = |p: &str| match root {
            Some(t) => t.path_of(p),
            None => PathBuf::from(p),
        };
        let mut files = Vec::new();
        match &std {
            Some((name, dir)) => compat::Version::load_std(name, &at(dir), &mut files),
            None => compat::Version::load(&at(program), &mut files),
        }
        .map_err(|e| anyhow::anyhow!("{}", ayu::package::describe(&files, &e)))
    };
    let new_name = new_rev.as_deref().unwrap_or("working tree");
    let old = load_at(Some(&old_tree)).with_context(|| format!("at {old_rev}"))?;
    let new = load_at(new_tree.as_ref()).with_context(|| format!("at {new_name}"))?;
    let report = compat::compare(&old, &new).map_err(|e| anyhow::anyhow!(e))?;
    let need = compat::needed(&report, strict);
    let (old_v, new_v) = (
        Version::parse(&old_rev),
        new_rev.as_deref().and_then(Version::parse).or(release),
    );
    let allowed = old_v.zip(new_v).map(|(a, b)| compat::allows(a, b));
    // Only a breaking change fails: a missing minor bump is a note.
    let ok = match allowed {
        Some(Some(b)) => need < Bump::Major || b == Bump::Major,
        Some(None) => false,
        None => true,
    };
    if json {
        use ayu::json::quote;
        let es: Vec<String> = report.entries.iter().map(|e| e.json()).collect();
        let opt = |v: Option<String>| v.map_or("null".to_string(), |v| quote(&v));
        println!(
            r#"{{"old":{},"new":{},"changes":[{}],"unchanged":{},"needs":{},"bump":{},"ok":{ok},"not_checked":{}}}"#,
            quote(&old_rev),
            quote(new_name),
            es.join(","),
            report.unchanged,
            quote(need.name()),
            opt(allowed.flatten().map(|b| b.name().to_string())),
            quote(compat::NOT_CHECKED)
        );
        return Ok(ok);
    }
    for e in &report.entries {
        println!("{}", e.describe());
    }
    let counts: Vec<String> = [Verdict::Breaking, Verdict::Compatible, Verdict::Unknown]
        .iter()
        .map(|v| format!("{} {}", report.count(*v), v.name()))
        .collect();
    println!(
        "compat {old_rev}..{new_name}: {}, {} unchanged",
        counts.join(", "),
        report.unchanged
    );
    let suggest = old_v.map_or(String::new(), |v| {
        format!(" (next: {})", compat::next(v, need))
    });
    let unknown = report.count(Verdict::Unknown);
    println!("needs a {} bump{suggest}", need.name());
    if unknown > 0 && need < Bump::Major {
        println!("{unknown} unknown: if any of them breaks callers, it needs a major bump");
    }
    match (old_v.zip(new_v), allowed) {
        (Some((a, b)), Some(Some(got))) if !ok => println!(
            "{a} -> {b} is a {} bump: a breaking change needs a major one{}",
            got.name(),
            if a.0 == 0 {
                " (before 1.0, a minor one)"
            } else {
                ""
            }
        ),
        (Some((a, b)), Some(Some(got))) if got < need => println!(
            "{a} -> {b} is a {} bump: these additions call for a {} one",
            got.name(),
            need.name()
        ),
        (Some((a, b)), Some(None)) => println!("{b} is not later than {a}"),
        _ => {}
    }
    println!("not checked: {}", compat::NOT_CHECKED);
    Ok(ok)
}

/// The repository's latest tag `vX.Y.Z`, by version.
fn latest_tag() -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["tag", "--list", "v*"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(ayu::module::Version::parse)
        .max()
        .map(|v| v.to_string())
}

/// What `ayu check --coverage` prints: the functions whose contract leaves
/// their result open, or could not be checked, then a count.
fn report_coverage(files: &[PathBuf], covered: &[ayu::verify::Coverage]) {
    use ayu::verify::Covered;
    let determined = covered
        .iter()
        .filter(|c| c.outcome == Covered::Determined)
        .count();
    for c in covered {
        if c.outcome == Covered::Determined {
            continue;
        }
        let at = match files.get(c.span.file as usize) {
            Some(f) => format!("{}:{}:{}", f.display(), c.span.line, c.span.col),
            None => format!("{}:{}", c.span.line, c.span.col),
        };
        println!("{at}: {}", c.describe());
    }
    println!(
        "coverage: the contracts of {determined} of {} function(s) with `ensures` determine their result",
        covered.len()
    );
}

fn ayu_files(path: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !path.is_dir() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
        .with_context(|| format!("reading {}", path.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    entries.sort();
    for p in entries {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if !name.starts_with('.') && name != "target" {
                ayu_files(&p, out)?;
            }
        } else if name.ends_with(".ayu") {
            out.push(p);
        }
    }
    Ok(())
}

/// The performance lint findings of the program at `input` (§12.3), with
/// what this run spent on each, most first. Those under 1% of the run are
/// only counted. Empty when the program has none, or does not lint.
fn perf_hints(input: &Path, spans: &[ayu::trace::Span]) -> String {
    let Ok(findings) = ayu::lint::lint(input) else {
        return String::new();
    };
    let total = ayu::trace::run_time(spans).max(1);
    let mut measured: Vec<(ayu::trace::Cost, &ayu::lint::Finding)> = findings
        .iter()
        .filter_map(|f| {
            let w = f.watch.as_ref()?;
            let c = ayu::trace::cost(spans, &w.func, w.callee.as_deref());
            let ran = c.calls > 0 && (w.callee.is_none() || c.inner > 0);
            ran.then_some((c, f))
        })
        .collect();
    if measured.is_empty() {
        return String::new();
    }
    measured.sort_by_key(|m| std::cmp::Reverse(m.0.ns));
    let ms = |ns: u64| format!("{:.3}ms", ns as f64 / 1e6);
    let mut out = String::from(
        "performance hints (lint rules that found these, with what this run spent on them):\n",
    );
    let mut small = 0;
    for (c, f) in &measured {
        let share = c.ns as f64 * 100.0 / total as f64;
        if share < 1.0 {
            small += 1;
            continue;
        }
        let w = f.watch.as_ref().expect("measured");
        let calls = |n: u64| {
            if n == 1 {
                "1 call".to_string()
            } else {
                format!("{n} calls")
            }
        };
        let what = match &w.callee {
            Some(callee) => format!(
                "'{callee}' ran {} inside {} of '{}' (at most {} in one), {}",
                calls(c.inner).replace("call", "time"),
                calls(c.calls),
                w.func,
                c.most,
                ms(c.ns)
            ),
            None => format!(
                "'{}' spent {} in its own code in {}",
                w.func,
                ms(c.ns),
                calls(c.calls)
            ),
        };
        out.push_str(&format!(
            "  {}:{}:{}: [{} {}] {what}, {share:.0}% of the run\n    {}\n",
            f.file.display(),
            f.span.line,
            f.span.col,
            f.rule.code,
            f.rule.name,
            f.message
        ));
    }
    if small > 0 {
        out.push_str(&format!("  ... and {small} more under 1% of the run\n"));
    }
    out
}

/// Ends the process with `status` when it is not 0 (`main`'s, SPEC §6.1),
/// after what was printed is written out.
fn exit_with(status: i32) {
    if status != 0 {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        std::process::exit(status);
    }
}
