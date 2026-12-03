//! `ayu caps`: what every function may touch.

use crate::effects::Effects;
use crate::typeck::{Builtin, Callee, TExpr, TExprKind, TProgram};
use std::collections::BTreeSet;
use std::fmt::Write;

/// A human-readable report: each function with its capabilities, then the
/// host imports the compiled module will have.
pub fn report(program: &TProgram) -> String {
    let width = program
        .funcs
        .iter()
        .map(|f| f.name.len())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for f in &program.funcs {
        let caps = if f.effects == Effects::NONE {
            "pure".to_string()
        } else {
            format!("with {}", f.effects)
        };
        let export = if f.export { "  (exported)" } else { "" };
        writeln!(out, "{:width$}  {caps}{export}", f.name).unwrap();
    }
    let mut imports = BTreeSet::new();
    let mut spawns = false;
    let mut threaded = false;
    for f in &program.funcs {
        collect_builtins(&f.body, &mut imports);
        spawns |= uses_spawn(&f.body);
        threaded |= crate::codegen::uses_threads(&f.body);
    }
    if imports.is_empty() && !threaded {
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
