//! Runs compiled modules with the `wasmi` interpreter and provides the host builtins.

use anyhow::{Context, Result, anyhow, bail};
use wasmi::{Caller, Engine, Linker, Module, Store, Val};

/// Host state: everything the program printed, in order.
#[derive(Default)]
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
    func.call(&mut store, &inputs, &mut outputs)
        .map_err(|e| anyhow!("runtime error: {e}"))?;

    let result = outputs.first().map(|v| match v {
        Val::I32(x) => *x as i64,
        Val::I64(x) => *x,
        other => panic!("unexpected result value {other:?}"),
    });
    Ok((result, store.into_data()))
}
