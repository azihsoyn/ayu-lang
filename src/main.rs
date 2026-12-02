use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  ayu build <file.ayu> [-o <out.wasm>]
  ayu run <file.ayu> [function] [int args...]   (function defaults to `main`)
  ayu test <file.ayu> [--json] [filter]         (run the file's `test` blocks)
  ayu check <file.ayu> [--json]                 (type-check, and report typed holes)
  ayu caps <file.ayu>                           (capabilities of every function)";

fn main() -> ExitCode {
    match real_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build") => {
            let (input, rest) = args[1..].split_first().context(USAGE)?;
            let output = match rest {
                [] => Path::new(input).with_extension("wasm"),
                [flag, out] if flag == "-o" => PathBuf::from(out),
                _ => bail!("{USAGE}"),
            };
            let wasm = compile_file(input)?;
            std::fs::write(&output, wasm)
                .with_context(|| format!("writing {}", output.display()))?;
            Ok(())
        }
        Some("check") => {
            let (input, json) = match &args[1..] {
                [input] => (input, false),
                [input, flag] if flag == "--json" => (input, true),
                [flag, input] if flag == "--json" => (input, true),
                _ => bail!("{USAGE}"),
            };
            let src = std::fs::read_to_string(input).with_context(|| format!("reading {input}"))?;
            let result = ayu::check_mode(&src, ayu::Mode::Test);
            if json {
                print!("{}", ayu::holes::json(input, &result));
                if result.is_err() {
                    std::process::exit(1);
                }
                return Ok(());
            }
            let program = result.map_err(|e| anyhow::anyhow!("{input}:{e}"))?;
            print!("{}", ayu::holes::report(&program, input));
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
        Some("test") => {
            let mut json = false;
            let mut rest = Vec::new();
            for a in &args[1..] {
                if a == "--json" {
                    json = true;
                } else {
                    rest.push(a.as_str());
                }
            }
            let (input, filter) = match rest.as_slice() {
                [input] => (*input, ""),
                [input, filter] => (*input, *filter),
                _ => bail!("{USAGE}"),
            };
            let src = std::fs::read_to_string(input).with_context(|| format!("reading {input}"))?;
            let program = ayu::check_mode(&src, ayu::Mode::Test)
                .map_err(|e| anyhow::anyhow!("{input}:{e}"))?;
            let results = ayu::runtime::run_tests(&ayu::generate(&program), filter);
            let failed = results.iter().filter(|r| r.failure.is_some()).count();
            if json {
                for r in &results {
                    println!("{}", r.to_json());
                }
            } else {
                for r in &results {
                    let ms = r.elapsed.as_secs_f64() * 1000.0;
                    match &r.failure {
                        None => println!("ok    {} ({ms:.1}ms)", r.name),
                        Some(msg) => {
                            println!("FAIL  {} ({ms:.1}ms)", r.name);
                            println!("      {msg}");
                            if !r.output.is_empty() {
                                let out: Vec<String> =
                                    r.output.iter().map(i64::to_string).collect();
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
            if failed > 0 {
                std::process::exit(1);
            }
            Ok(())
        }
        Some("caps") => {
            let [_, input] = args.as_slice() else {
                bail!("{USAGE}")
            };
            let src = std::fs::read_to_string(input).with_context(|| format!("reading {input}"))?;
            let program = ayu::check(&src).map_err(|e| anyhow::anyhow!("{input}:{e}"))?;
            print!("{}", ayu::caps::report(&program));
            Ok(())
        }
        Some("run") => {
            let (input, rest) = args[1..].split_first().context(USAGE)?;
            let (name, int_args) = match rest.split_first() {
                Some((name, rest)) => (name.as_str(), rest),
                None => ("main", rest),
            };
            let int_args = int_args
                .iter()
                .map(|a| {
                    a.parse::<i64>()
                        .with_context(|| format!("not an integer: {a}"))
                })
                .collect::<Result<Vec<_>>>()?;
            let wasm = compile_file(input)?;
            let (result, _) = ayu::runtime::run(&wasm, name, &int_args, true)?;
            if let Some(v) = result {
                println!("=> {v}");
            }
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

fn compile_file(path: &str) -> Result<Vec<u8>> {
    let src = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    let program = ayu::check(&src).map_err(|e| anyhow::anyhow!("{path}:{e}"))?;
    for h in &program.holes {
        eprintln!(
            "warning: {path}:{}:{}: unfinished hole ?{} (the program stops if it is reached; see `ayu check {path}`)",
            h.span.line, h.span.col, h.name
        );
    }
    Ok(ayu::generate(&program))
}
