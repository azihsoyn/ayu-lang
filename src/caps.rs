//! `ayu caps`: what every function may touch.

use crate::effects::Effects;
use crate::typeck::{Builtin, Callee, TExpr, TExprKind, TProgram};
use std::collections::BTreeSet;
use std::fmt::Write;

/// A human-readable report: each function with its capabilities, then the
/// host imports the compiled module will have.
pub fn report(program: &TProgram) -> String {
    // What makes an `Err` with its provenance is pure, and the program
    // does not call it by name (SPEC §5).
    let shown = |f: &crate::typeck::TFunc| crate::typeck::provenance_helper(f).is_none();
    let width = program
        .funcs
        .iter()
        .filter(|f| shown(f))
        .map(|f| f.name.len())
        .max()
        .unwrap_or(0);
    let live = crate::codegen::reachable(program);
    let mut out = String::new();
    for (f, _) in program
        .funcs
        .iter()
        .zip(&live)
        .filter(|(f, l)| **l && shown(f))
    {
        let caps = if f.effects == Effects::NONE {
            "pure".to_string()
        } else {
            format!("with {}", f.effects)
        };
        let export = if f.export { "  (exported)" } else { "" };
        writeln!(out, "{:width$}  {caps}{export}", f.name).unwrap();
    }
    let dead = live.iter().filter(|l| !**l).count();
    if dead > 0 {
        writeln!(
            out,
            "({dead} more function(s) are never called from an export or a test, so they are not compiled)"
        )
        .unwrap();
    }
    let mut imports = BTreeSet::new();
    let mut externs = Vec::new();
    let mut spawns = false;
    let mut threaded = false;
    // Only what can run is compiled, so only its imports are in the module.
    for f in program
        .funcs
        .iter()
        .zip(&live)
        .filter(|(_, l)| **l)
        .map(|(f, _)| f)
    {
        collect_builtins(&f.body, &mut imports);
        if let Some((module, name)) = &f.import {
            externs.push(format!("{module}.{name}"));
        }
        spawns |= uses_spawn(&f.body);
        threaded |= f.ready || crate::codegen::uses_threads(&f.body);
    }
    if imports.is_empty() && externs.is_empty() && !threaded {
        out.push_str("\nimports: none (the module cannot touch the outside world)\n");
    } else {
        out.push_str("\nimports:\n");
        for b in imports {
            writeln!(
                out,
                "  {}.{}  ({})",
                b.effect().import_module(),
                b.name(),
                b.effect().name()
            )
            .unwrap();
        }
        for e in &externs {
            writeln!(out, "  {e}  (Ffi: an `extern` function)").unwrap();
        }
        // wasi-threads fixes these names, so any wasi-threads host can run the module.
        if spawns {
            out.push_str("  wasi.thread-spawn  (Spawn)\n");
        }
        if threaded {
            out.push_str("  env.memory  (shared memory, one per run)\n");
        }
    }
    out.push_str("\nobservability (not a capability; only observes):\n  ayu:trace.enter, ayu:trace.exit  (off until the host enables tracing; `ayu build --no-trace` removes them)\n");
    out
}

fn uses_spawn(e: &TExpr) -> bool {
    let mut found = matches!(e.kind, TExprKind::Spawn { .. });
    crate::typeck::for_each_child_ref(e, &mut |c| found |= uses_spawn(c));
    found
}

fn collect_builtins(e: &TExpr, out: &mut BTreeSet<Builtin>) {
    if let TExprKind::Call(Callee::Builtin(b), _) = &e.kind {
        out.insert(*b);
    }
    crate::typeck::for_each_child_ref(e, &mut |c| collect_builtins(c, out));
}
