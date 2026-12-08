//! `ayu caps`: what every function may touch.
//!
//! For a function with `Net`, also which way its connections go (SPEC §16,
//! "Where the network goes"): whether it reaches a `listen` (`listen`,
//! `listen_on`), a connect (`http_send`), or both, through the calls,
//! spawns and closures that decide what is compiled ([`net_directions`]).
//! The reports end with the program's `[net]` and `[fs]` (SPEC §12.5).

use crate::dirs::{Access, Dirs};
use crate::effects::{Effect, Effects};
use crate::peers::{Direction, Peers};
use crate::typeck::{Builtin, Callee, TExpr, TExprKind, TProgram};
use std::collections::BTreeSet;
use std::fmt::Write;

/// A human-readable report: each function with its capabilities, then the
/// host imports the compiled module will have.
pub fn report(program: &TProgram) -> String {
    report_with(program, None, None)
}

/// The directions a builtin's connection goes, if it makes one.
fn direction(b: Builtin) -> Option<Direction> {
    match b {
        Builtin::Listen | Builtin::ListenOn => Some(Direction::Listen),
        Builtin::HttpSend | Builtin::HttpRange | Builtin::HttpOpen | Builtin::HttpBegin => {
            Some(Direction::Connect)
        }
        _ => None,
    }
}

/// For each function, the directions of the connections it can make: those
/// of the builtins it calls, and of every function it calls, spawns or makes
/// a closure of, as [`crate::codegen::reachable`] follows them.
pub fn net_directions(program: &TProgram) -> Vec<BTreeSet<Direction>> {
    fn walk(e: &TExpr, dirs: &mut BTreeSet<Direction>, callees: &mut Vec<usize>) {
        match &e.kind {
            TExprKind::Call(Callee::Builtin(b), _) => dirs.extend(direction(*b)),
            TExprKind::Call(Callee::Func(i), _)
            | TExprKind::Spawn {
                callee: Callee::Func(i),
                ..
            } => callees.push(*i),
            TExprKind::MakeClosure { func, .. } => callees.push(*func),
            _ => {}
        }
        crate::typeck::for_each_child_ref(e, &mut |c| walk(c, dirs, callees));
    }
    let mut dirs = Vec::with_capacity(program.funcs.len());
    let mut calls = Vec::with_capacity(program.funcs.len());
    for f in &program.funcs {
        let (mut d, mut c) = (BTreeSet::new(), Vec::new());
        walk(&f.body, &mut d, &mut c);
        dirs.push(d);
        calls.push(c);
    }
    // Until nothing changes: a direction a callee reaches, its callers reach.
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..dirs.len() {
            let mut add = BTreeSet::new();
            for &j in &calls[i] {
                add.extend(dirs[j].difference(&dirs[i]).copied());
            }
            if !add.is_empty() {
                dirs[i].extend(add);
                changed = true;
            }
        }
    }
    dirs
}

/// A function's capabilities as `ayu caps` shows them: `Net` with the
/// directions it reaches, `Net (listen, connect)`.
fn shown_caps(effects: Effects, dirs: &BTreeSet<Direction>) -> String {
    let mut names: Vec<String> = effects
        .names()
        .into_iter()
        .map(|n| {
            if n == Effect::Net.name() && !dirs.is_empty() {
                let d: Vec<&str> = dirs.iter().map(|d| d.key()).collect();
                format!("{n} ({})", d.join(", "))
            } else {
                n
            }
        })
        .collect();
    names.extend(effects.vars().map(crate::effects::var_name));
    names.join(", ")
}

/// The program's `[net]`, as the reports end with it.
fn peers_text(peers: Option<&Peers>) -> String {
    let Some(peers) = peers else {
        return "\nnet: no [net] in ayu.toml, so the host does not limit where the program listens or connects\n".to_string();
    };
    let mut out =
        String::from("\nnet ([net] in ayu.toml: the host refuses any other listen or connect):\n");
    for dir in [Direction::Listen, Direction::Connect] {
        let list: Vec<String> = peers.list(dir).iter().map(|p| format!("\"{p}\"")).collect();
        let list = if list.is_empty() {
            "none".to_string()
        } else {
            list.join(", ")
        };
        writeln!(out, "  {:7}  {list}", dir.key()).unwrap();
    }
    out
}

/// The program's `[fs]`, as the reports end with it.
fn dirs_text(dirs: Option<&Dirs>) -> String {
    let Some(dirs) = dirs else {
        return "\nfs: no [fs] in ayu.toml, so the host does not limit which files the program reads and writes\n".to_string();
    };
    let mut out = String::from(
        "\nfs ([fs] in ayu.toml: the host refuses any other file; write implies read):\n",
    );
    for access in [Access::Read, Access::Write] {
        let list: Vec<String> = dirs.list(access).iter().map(|d| format!("{d:?}")).collect();
        let list = if list.is_empty() {
            "none".to_string()
        } else {
            list.join(", ")
        };
        writeln!(out, "  {:5}  {list}", access.key()).unwrap();
    }
    out
}

/// `ayu caps --json`: each compiled function with its capabilities (and
/// `net`, the directions of a function with `Net`), the module's imports,
/// and the program's `[net]` and `[fs]` (`null` without one).
pub fn report_json(program: &TProgram, peers: Option<&Peers>, files: Option<&Dirs>) -> String {
    use crate::json::quote;
    let live = crate::codegen::reachable(program);
    let dirs = net_directions(program);
    let mut funcs = Vec::new();
    let mut imports = BTreeSet::new();
    for (i, f) in program.funcs.iter().enumerate() {
        if !live[i] || crate::typeck::provenance_helper(f).is_some() {
            continue;
        }
        collect_builtins(&f.body, &mut imports);
        let caps: Vec<String> = f.effects.names().iter().map(|n| quote(n)).collect();
        let mut fields = vec![
            format!("\"name\":{}", quote(&f.name)),
            format!("\"caps\":[{}]", caps.join(",")),
        ];
        if f.effects.contains(Effect::Net) {
            let d: Vec<String> = dirs[i].iter().map(|d| quote(d.key())).collect();
            fields.push(format!("\"net\":[{}]", d.join(",")));
        }
        fields.push(format!("\"exported\":{}", f.export));
        funcs.push(format!("{{{}}}", fields.join(",")));
    }
    let imports: Vec<String> = imports
        .iter()
        .map(|b| quote(&format!("{}.{}", b.effect().import_module(), b.name())))
        .collect();
    let net = match peers {
        None => "null".to_string(),
        Some(p) => {
            let list = |dir| {
                let l: Vec<String> = p.list(dir).iter().map(|p| quote(&p.to_string())).collect();
                format!("[{}]", l.join(","))
            };
            format!(
                "{{\"listen\":{},\"connect\":{}}}",
                list(Direction::Listen),
                list(Direction::Connect)
            )
        }
    };
    let fs = match files {
        None => "null".to_string(),
        Some(d) => {
            let list = |access| {
                let l: Vec<String> = d.list(access).iter().map(|p| quote(p)).collect();
                format!("[{}]", l.join(","))
            };
            format!(
                "{{\"read\":{},\"write\":{}}}",
                list(Access::Read),
                list(Access::Write)
            )
        }
    };
    format!(
        "{{\"functions\":[{}],\"imports\":[{}],\"net\":{net},\"fs\":{fs}}}\n",
        funcs.join(","),
        imports.join(",")
    )
}

/// [`report`], ending with the program's `[net]` and `[fs]`: each if the
/// program has it, or if the module imports what it would limit.
pub fn report_with(program: &TProgram, peers: Option<&Peers>, files: Option<&Dirs>) -> String {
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
    let dirs = net_directions(program);
    let mut out = String::new();
    for ((f, _), dirs) in program
        .funcs
        .iter()
        .zip(&live)
        .zip(&dirs)
        .filter(|((f, l), _)| **l && shown(f))
    {
        let observes = f
            .import
            .as_ref()
            .is_some_and(|(m, _)| m == crate::codegen::SCALE_MODULE);
        let caps = if observes {
            "pure (only observes: assert_scales)".to_string()
        } else if f.effects == Effects::NONE {
            "pure".to_string()
        } else {
            format!("with {}", shown_caps(f.effects, dirs))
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
    let mut scales = false;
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
            // `assert_scales`'s imports only observe (see below).
            if module == crate::codegen::SCALE_MODULE {
                scales = true;
            } else {
                externs.push(format!("{module}.{name}"));
            }
        }
        spawns |= uses_spawn(&f.body);
        threaded |= f.ready || crate::codegen::uses_threads(&f.body);
    }
    let imports_net = imports.iter().any(|b| b.effect() == Effect::Net);
    let imports_fs = imports.iter().any(|b| b.effect() == Effect::Fs);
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
    if scales {
        out.push_str("  ayu:scale.scale_counting, scale_start, scale_stop  (assert_scales: the instructions a call runs, counted under `ayu test`)\n");
    }
    if spawns {
        out.push_str("\nruntime (not a capability; reaches only the program's own tasks):\n  greent.wake_all  (`cancel` wakes the tasks that wait, on a host that can; elsewhere it answers that it cannot)\n");
    }
    if peers.is_some() || imports_net {
        out.push_str(&peers_text(peers));
    }
    if files.is_some() || imports_fs {
        out.push_str(&dirs_text(files));
    }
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
