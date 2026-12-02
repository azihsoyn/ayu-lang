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
    for f in &program.funcs {
        collect_builtins(&f.body, &mut imports);
    }
    let observe = "\nobservability (not a capability; only observes):\n  ayu:trace.enter, ayu:trace.exit  (off until the host enables tracing; `ayu build --no-trace` removes them)\n";
    if imports.is_empty() {
        out.push_str("\nimports: none (the module cannot touch the outside world)\n");
        out.push_str(observe);
        return out;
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
    }
    out.push_str(observe);
    out
}

fn collect_builtins(e: &TExpr, out: &mut BTreeSet<Builtin>) {
    if let TExprKind::Call(Callee::Builtin(b), _) = &e.kind {
        out.insert(*b);
    }
    crate::typeck::for_each_child_ref(e, &mut |c| collect_builtins(c, out));
}
