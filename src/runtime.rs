//! Runs compiled modules with the `wasmi` interpreter and provides the host builtins.

use anyhow::{Context, Result, anyhow, bail};
use wasmi::{Caller, Engine, Linker, Module, Store, Val};

/// Host state: everything the program printed, in order.
#[derive(Debug, Default)]
pub struct Host {
    pub output: Vec<i64>,
    pub echo: bool,
}

/// Instantiates `wasm` and calls the exported function `name` with `args`.
/// Returns the function's result (if any) and the host state.
pub fn run(wasm: &[u8], name: &str, args: &[i64], echo: bool) -> Result<(Option<i64>, Host)> {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).map_err(|e| anyhow!("invalid module: {e}"))?;
    let mut store = Store::new(
        &engine,
        Host {
            output: Vec::new(),
            echo,
        },
    );
    let mut linker = <Linker<Host>>::new(&engine);
    linker
        .func_wrap(
            "ayu:stdio",
            "print",
            |mut caller: Caller<'_, Host>, v: i64| {
                let host = caller.data_mut();
                if host.echo {
                    println!("{v}");
                }
                host.output.push(v);
            },
        )
        .map_err(|e| anyhow!("{e}"))?;
    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(|e| anyhow!("{e}"))?;
    let func = instance
        .get_func(&store, name)
        .with_context(|| format!("no exported function named '{name}' (did you mark it `pub`?)"))?;

    let ty = func.ty(&store);
    if ty.params().len() != args.len() {
        bail!(
            "'{name}' takes {} argument(s), but {} were given",
            ty.params().len(),
            args.len()
        );
    }
    // Every parameter is either int (i64) or bool (i32).
    let inputs: Vec<Val> = ty
        .params()
        .iter()
        .zip(args)
        .map(|(t, a)| match t {
            wasmi::ValType::I32 => Val::I32(*a as i32),
            _ => Val::I64(*a),
        })
        .collect();
    let mut outputs: Vec<Val> = ty
        .results()
        .iter()
        .map(|t| Val::default_for_ty(*t))
        .collect();
    if let Err(e) = func.call(&mut store, &inputs, &mut outputs) {
        let site = instance
            .get_global(&store, "ayu_fail")
            .and_then(|g| g.get(&store).i32())
            .unwrap_or(0);
        match failed_site(wasm, site) {
            Some(msg) => bail!("{msg}"),
            None => bail!("runtime error: {e}"),
        }
    }

    let result = outputs.first().map(|v| match v {
        Val::I32(x) => *x as i64,
        Val::I64(x) => *x,
        other => panic!("unexpected result value {other:?}"),
    });
    Ok((result, store.into_data()))
}

/// One entry of the `ayu:sites` custom section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteRecord {
    pub kind: String,
    pub func: String,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

/// Reads the contract and hole sites that the compiler embedded in `wasm`.
pub fn sites(wasm: &[u8]) -> Vec<SiteRecord> {
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let Ok(wasmparser::Payload::CustomSection(c)) = payload else {
            continue;
        };
        if c.name() != crate::codegen::SITES_SECTION {
            continue;
        }
        return String::from_utf8_lossy(c.data())
            .lines()
            .filter_map(|line| {
                let mut f = line.splitn(5, '\t');
                Some(SiteRecord {
                    kind: f.next()?.to_string(),
                    func: f.next()?.to_string(),
                    line: f.next()?.parse().ok()?,
                    col: f.next()?.parse().ok()?,
                    text: f.next()?.to_string(),
                })
            })
            .collect();
    }
    Vec::new()
}

/// Explains a failure of site `id` (1-based), if the module recorded one.
fn failed_site(wasm: &[u8], id: i32) -> Option<String> {
    let index = usize::try_from(id).ok()?.checked_sub(1)?;
    let s = sites(wasm).into_iter().nth(index)?;
    let at = format!("{}:{}", s.line, s.col);
    Some(match s.kind.as_str() {
        "requires" => format!(
            "precondition failed at {at}: '{}' requires {}; the caller passed arguments that break it",
            s.func, s.text
        ),
        "ensures" => format!(
            "postcondition failed at {at}: '{}' ensures {}, but its result breaks it",
            s.func, s.text
        ),
        _ => format!(
            "reached the unfinished hole {} in '{}' at {at}; fill it in (`ayu check` shows what it needs)",
            s.text, s.func
        ),
    })
}
