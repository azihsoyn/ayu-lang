//! The checked bodies of a program's functions as text, which
//! `tests/selfhost.rs` compares with what `selfhost/typeck/body.ayu` makes.

use super::*;

/// Each function of the main package, one a line, in the order of the signatures: its locals' types and its body, or the
/// error in it. What the Ayu checker does not do yet is `(other)`.
/// With `all`, those of every package and the prelude's too.
pub fn bodies(program: &Program, all: bool) -> Result<String, CompileError> {
    let mut types = Types::new();
    let mut g = declare(program, &mut types)?;
    // (With the slots of its mocks, as `check_versioned` gives them: a
    // mocked function's body is its guard.)
    (g.mocking, g.mocks) = find_mocks(program, &g);
    let (mut sites, mut holes) = (Sites::default(), Vec::new());
    let mut decided = Decided::new();
    let mut out = String::new();
    // The prelude's functions come last, and first of them one that says it
    // is the prelude's (a trait's own methods do not).
    let program = g.sigs.iter().take_while(|s| all || !s.decl.prelude);
    for (i, sig) in program.enumerate() {
        let d = sig.decl;
        let required = d.owner.as_ref().is_some_and(|o| o.required);
        if required || !(all || d.package.is_empty()) {
            continue;
        }
        // A generic function is checked once, with its type parameters as
        // they are.
        let args = param_tys(&mut types, d.generics.len());
        let concrete = d.generics.is_empty();
        out += &format!("fn {i}@{}:{} ", d.span.line, d.span.col);
        let checker = FnChecker::new(
            &g,
            &mut types,
            &mut sites,
            &mut holes,
            &mut decided,
            i,
            args,
            concrete,
        );
        match checker.check() {
            Ok(checked) => dump_checked(&mut types, &g.adts, &checked, &mut out),
            Err(e) => {
                out += &format!("error {}:{}: {}", e.span.line, e.span.col, e.message);
            }
        }
        out += "\n";
    }
    Ok(out)
}

/// A checked function: its locals' types, its contracts and its body, and the
/// same of each closure in it.
fn dump_checked(
    types: &mut Types,
    adts: &[AdtDef],
    (f, closures, calls): &(TFunc, Vec<TFunc>, Vec<Instance>),
    out: &mut String,
) {
    // What a call is of, by its place in `calls`.
    let calls =
        |types: &Types| -> Vec<String> { calls.iter().map(|c| callee(types, adts, c)).collect() };
    let calls = calls(types);
    let calls = &Names {
        function: &|callee| match callee {
            Callee::Pending(slot) => calls[slot].clone(),
            other => format!("{other:?}"),
        },
        closure: &|i| i,
    };
    let locals: Vec<String> = f
        .params
        .iter()
        .chain(&f.locals)
        .map(|t| show(types, adts, &[], *t))
        .collect();
    *out += &format!("[{}] ", locals.join(", "));
    let requires = f.requires.iter().map(|(_, c)| ("requires", c));
    let ensures = f.ensures.iter().map(|(_, c)| ("ensures", c));
    let same = f.same.iter().map(|(_, c)| ("same", c));
    for (word, c) in requires.chain(ensures).chain(same) {
        *out += &format!("{word} ");
        dump(types, adts, calls, c, out);
        *out += " ";
    }
    dump(types, adts, calls, &f.body, out);
    for c in closures {
        let locals: Vec<String> = c
            .params
            .iter()
            .chain(&c.locals)
            .map(|t| show(types, adts, &[], *t))
            .collect();
        let ty = types.intern(TyKind::Fn(c.params.clone(), c.ret, c.effects));
        let ty = show(types, adts, &[], ty);
        *out += &format!(" | [{}] -> {ty} ", locals.join(", "));
        dump(types, adts, calls, &c.body, out);
    }
}

/// Each function that the program comes to run, one a line: `12[Int]`, and
/// for a generic one its body after a tab. It follows the calls as
/// [`check_versioned`] does.
pub fn instances(program: &Program) -> Result<String, CompileError> {
    let mut types = Types::new();
    let mut g = declare(program, &mut types)?;
    // (With the slots of its mocks, as `check_versioned` gives them, so that
    // a mocked function's real instance is listed where the check has it.)
    (g.mocking, g.mocks) = find_mocks(program, &g);
    let (mut sites, mut holes) = (Sites::default(), Vec::new());
    let mut decided = Decided::new();
    let mut check = |types: &mut Types, i: usize, args: Vec<Ty>, concrete: bool| {
        FnChecker::new(
            &g,
            types,
            &mut sites,
            &mut holes,
            &mut decided,
            i,
            args,
            concrete,
        )
        .check()
    };
    let mut queue: Vec<Instance> = Vec::new();
    for (i, sig) in g.sigs.iter().enumerate() {
        let d = sig.decl;
        if d.generics.is_empty() {
            if !d.prelude {
                queue.push((i, Vec::new()));
            }
        } else if !d.owner.as_ref().is_some_and(|o| o.required) {
            let args = param_tys(&mut types, d.generics.len());
            check(&mut types, i, args, false)?;
        }
    }
    let mut seen: std::collections::HashSet<Instance> = queue.iter().cloned().collect();
    let roots = queue.len();
    let mut out = String::new();
    let mut next = 0;
    while let Some((i, args)) = queue.get(next).cloned() {
        next += 1;
        out += &callee(&types, &g.adts, &(i, args.clone()));
        let generic = !args.is_empty();
        let checked = check(&mut types, i, args, true)?;
        if generic {
            out += "\t";
            dump_checked(&mut types, &g.adts, &checked, &mut out);
        }
        out += "\n";
        for key in checked.2 {
            if seen.insert(key.clone()) {
                queue.push(key.clone());
            }
            // The same limits as a build's ([`check_versioned`]).
            grows_too_much(&types, queue.len() - roots, &key.1, g.sigs[i].decl.span)?;
        }
    }
    Ok(out)
}

/// The whole program as the later stages take it, one function a line, each
/// with its closures: what [`check_versioned`] makes, in which a function is
/// named by its signature and type arguments (`12[Int]`, and `12[Int]#0` for
/// its first closure), not by its place.
pub fn linked(program: &Program) -> Result<String, CompileError> {
    let typed = check_versioned(program, &[], Versions::default())?;
    let names = linked_names(program, &typed)?;
    Ok(dump_linked(&typed, &names, false))
}

/// The same as a build takes it, without the checks of the standard packages
/// that are proved ([`crate::std_proofs`]), and where the index of an array
/// is proved to be in range at the end of each function's line.
pub fn built(program: &Program) -> Result<String, CompileError> {
    let mut typed = check_versioned(program, &[], Versions::default())?;
    let names = linked_names(program, &typed)?;
    crate::std_proofs::apply(&mut typed);
    let mut out = String::new();
    for (line, f) in dump_linked(&typed, &names, false).lines().zip(&typed.funcs) {
        let mut sure = std::collections::BTreeSet::new();
        crate::verify::each_expr(&f.body, &mut |e| {
            if let TExprKind::ArrayOp(
                ArrayOp::Get(site)
                | ArrayOp::Set(site)
                | ArrayOp::Append(site)
                | ArrayOp::AppendStr(site)
                | ArrayOp::AppendWord(site)
                | ArrayOp::Word(site),
                ..,
            ) = &e.kind
                && typed.proved_bounds.contains(site)
            {
                sure.insert((e.span.line, e.span.col));
            }
        });
        out += line;
        for (line, col) in sure {
            out += &format!(" sure {line}:{col}");
        }
        out += "\n";
    }
    Ok(out)
}

/// The same after [`crate::perceus::optimize`], with the locals that are
/// borrowed, and without `same as`, which is no part of a build.
pub fn counted(program: &Program) -> Result<String, CompileError> {
    counted_with(program, false)
}

/// [`counted`] with the regions a build puts in (`src/region.rs`).
pub fn regioned(program: &Program) -> Result<String, CompileError> {
    counted_with(program, true)
}

fn counted_with(program: &Program, regions: bool) -> Result<String, CompileError> {
    let mut typed = check_versioned(program, &[], Versions::default())?;
    let names = linked_names(program, &typed)?;
    typed.regions = regions;
    crate::perceus::optimize(&mut typed);
    Ok(dump_linked(&typed, &names, true))
}

/// What the range analysis ([`crate::range`]) proves of each function after
/// [`crate::perceus::optimize`], one a line: the place of each operation and
/// what cannot happen there, `o` for an overflow or an index or an amount
/// out of range, `z` for a division by 0, `u` for a negative dividend.
pub fn ranges(program: &Program) -> Result<String, CompileError> {
    let mut typed = check_versioned(program, &[], Versions::default())?;
    let (names, _) = linked_names(program, &typed)?;
    crate::perceus::optimize(&mut typed);
    let found = crate::codegen::ranges_of(&typed);
    fn walk(e: &TExpr, found: &crate::range::Ranges, all: &mut Vec<String>) {
        let mut marks = String::new();
        for (yes, mark) in [
            (found.no_overflow(e), 'o'),
            (found.nonzero_divisor(e), 'z'),
            (found.unsigned_division(e), 'u'),
        ] {
            marks.extend(yes.then_some(mark));
        }
        if !marks.is_empty() {
            all.push(format!("{}:{}{marks}", e.span.line, e.span.col));
        }
        for_each_child_ref(e, &mut |c| walk(c, found, all));
    }
    let mut out = String::new();
    for (f, name) in typed.funcs.iter().zip(&names) {
        let mut all = Vec::new();
        for (_, c) in f.requires.iter().chain(&f.ensures) {
            walk(c, &found, &mut all);
        }
        walk(&f.body, &found, &mut all);
        all.sort();
        out += &format!("{name}\t{}\n", all.join(" "));
    }
    Ok(out)
}

/// The name of each function, and for a closure its number in its function.
fn linked_names(
    program: &Program,
    typed: &TProgram,
) -> Result<(Vec<String>, Vec<usize>), CompileError> {
    let instances = instances(program)?;
    let mut names: Vec<String> = instances
        .lines()
        .map(|l| l.split('\t').next().unwrap_or_default().to_string())
        .collect();
    let owners = names.len();
    // A function's closures follow those of the functions before it.
    fn closures(e: &TExpr, funcs: &[TFunc], last: &mut usize) {
        if let TExprKind::MakeClosure { func, .. } = &e.kind {
            *last = (*last).max(func + 1);
            closures(&funcs[*func].body, funcs, last);
        }
        for_each_child_ref(e, &mut |c| closures(c, funcs, last));
    }
    let mut number = vec![0; typed.funcs.len()];
    for i in 0..owners {
        let f = &typed.funcs[i];
        let first = names.len();
        let mut last = first;
        closures(&f.body, &typed.funcs, &mut last);
        for (_, c) in f.requires.iter().chain(&f.ensures).chain(&f.same) {
            closures(c, &typed.funcs, &mut last);
        }
        for c in &f.trusted {
            closures(c, &typed.funcs, &mut last);
        }
        for (k, n) in number[first..last].iter_mut().enumerate() {
            *n = k;
            names.push(format!("{}#{k}", names[i]));
        }
    }
    Ok((names, number))
}

fn dump_linked(
    typed: &TProgram,
    (names, number): &(Vec<String>, Vec<usize>),
    counted: bool,
) -> String {
    let (types, adts) = (&typed.types, &typed.adts[..]);
    let calls = Names {
        function: &|callee| match callee {
            Callee::Func(i) => names[i].clone(),
            other => format!("{other:?}"),
        },
        closure: &|i| number[i],
    };
    let mut out = String::new();
    for (f, name) in typed.funcs.iter().zip(names) {
        let name_of = |i: usize| match f.local_names.get(i) {
            // The compiler's own variables start with `?`.
            Some((Some(n), ..)) if !n.starts_with('?') => format!("{n}: "),
            _ => String::new(),
        };
        let locals: Vec<String> = f
            .params
            .iter()
            .chain(&f.locals)
            .enumerate()
            .map(|(i, t)| name_of(i) + &show(types, adts, &[], *t))
            .collect();
        let result = f.result_local.map_or("-".to_string(), |i| i.to_string());
        out += &format!(
            "{name}\t{} -> {} [{}] {result} ",
            f.params.len(),
            show(types, adts, &[], f.ret),
            locals.join(", ")
        );
        let requires = f.requires.iter().map(|(_, c)| ("requires", c));
        let ensures = f.ensures.iter().map(|(_, c)| ("ensures", c));
        let same = f.same.iter().filter(|_| !counted);
        let same = same.map(|(_, c)| ("same", c));
        for (word, c) in requires.chain(ensures).chain(same) {
            out += &format!("{word} ");
            dump(types, adts, &calls, c, &mut out);
            out += " ";
        }
        dump(types, adts, &calls, &f.body, &mut out);
        if counted {
            out += " borrowed";
            for (i, _) in f.borrowed.iter().enumerate().filter(|(_, b)| **b) {
                out += &format!(" {i}");
            }
        }
        out += "\n";
    }
    out
}

/// What a dump calls the functions and closures it names.
struct Names<'a> {
    function: &'a dyn Fn(Callee) -> String,
    closure: &'a dyn Fn(usize) -> usize,
}

/// The locals of a call that waits, for the value and the result.
fn waits(c: Option<&Cancellable>) -> String {
    c.map_or(String::new(), |c| format!(" {} {}", c.value, c.result))
}

/// A function and its type arguments: `12[Int, String]`.
fn callee(types: &Types, adts: &[AdtDef], (fi, args): &Instance) -> String {
    if args.is_empty() {
        return fi.to_string();
    }
    let args: Vec<String> = args.iter().map(|t| show(types, adts, &[], *t)).collect();
    format!("{fi}[{}]", args.join(", "))
}

/// `(kind@line:col:Type parts...)`.
fn dump(types: &Types, adts: &[AdtDef], calls: &Names<'_>, e: &TExpr, out: &mut String) {
    let mut children: Vec<Option<&TExpr>> = Vec::new();
    let head = match &e.kind {
        TExprKind::Int(n) => ("int", format!(" {n}")),
        TExprKind::LogLevel => ("builtin", " LogLevel".to_string()),
        TExprKind::HashSeed => ("builtin", " HashSeed".to_string()),
        TExprKind::TzData => ("builtin", " TzData".to_string()),
        TExprKind::DebugOutput => ("debug", String::new()),
        TExprKind::Float(_) => ("float", String::new()),
        TExprKind::Char(c) => ("char", format!(" {c}")),
        TExprKind::Bool(b) => ("bool", format!(" {b}")),
        TExprKind::Unit => ("unit", String::new()),
        TExprKind::Hole(_) => ("hole", String::new()),
        TExprKind::CaseValue => ("case_value", String::new()),
        TExprKind::CaseRun { test, case, value } => {
            children.push(value.as_deref());
            ("case_run", format!(" {test} {case}"))
        }
        TExprKind::Bench(op, xs) => {
            children.extend(xs.iter().map(Some));
            ("bench", format!(" {op:?}"))
        }
        TExprKind::Mock(op, xs) => {
            children.extend(xs.iter().map(Some));
            let (name, k) = match op {
                MockOp::Set(k) => ("Set", k),
                MockOp::Get(k) => ("Get", k),
                MockOp::IsSet(k) => ("IsSet", k),
            };
            ("mock", format!(" {name} {k}"))
        }
        TExprKind::Str(s) => {
            let s = s.replace('\\', "\\\\").replace('\n', "\\n");
            ("str", format!(" {}", s.replace('\r', "\\r")))
        }
        TExprKind::Local(i) => ("local", format!(" {i}")),
        TExprKind::Move(i) => ("move", format!(" {i}")),
        TExprKind::SetLocal(i, x) => {
            children.push(Some(x));
            ("set", format!(" {i}"))
        }
        TExprKind::Call(f @ (Callee::Pending(_) | Callee::Func(_)), xs) => {
            children.extend(xs.iter().map(Some));
            ("call", format!(" {}", (calls.function)(*f)))
        }
        TExprKind::Call(Callee::Builtin(b), xs) => {
            children.extend(xs.iter().map(Some));
            ("builtin", format!(" {b:?}"))
        }
        TExprKind::Alloc {
            tmp,
            tag: None,
            fields,
        } => {
            children.extend(fields.iter().map(Some));
            ("new", format!(" {tmp}"))
        }
        TExprKind::Alloc {
            tmp,
            tag: Some(tag),
            fields,
        } => {
            children.extend(fields.iter().map(Some));
            ("ctor", format!(" {tag} {tmp}"))
        }
        TExprKind::Load { obj, offset, take } => {
            children.push(Some(obj));
            let word = if *take { "take" } else { "field" };
            (word, format!(" {}", offset / SLOT))
        }
        TExprKind::Num(op, xs) => {
            children.extend(xs.iter().map(Some));
            ("op", format!(" Num{op:?}[]"))
        }
        TExprKind::StrLen(x) => {
            children.push(Some(x));
            ("op", " StrLen[]".to_string())
        }
        TExprKind::StrOp(op, xs) => {
            children.extend(xs.iter().map(Some));
            ("op", format!(" Str{op:?}[]"))
        }
        TExprKind::ArrayOp(op, xs, tmps) => {
            children.extend(xs.iter().map(Some));
            // Without the number of its check, `Get(3)`.
            let name = format!("{op:?}");
            let name = name.split('(').next().unwrap_or_default();
            let tmps: Vec<String> = tmps.iter().map(u32::to_string).collect();
            ("op", format!(" Array{name}[{}]", tmps.join(" ")))
        }
        TExprKind::ToStr(x) => {
            children.push(Some(x));
            ("text", String::new())
        }
        TExprKind::Unary(op, x) => {
            children.push(Some(x));
            let op = match op {
                UnOp::Neg => "-",
                UnOp::Not => "!",
            };
            ("unary", format!(" {op}"))
        }
        TExprKind::Binary(op, l, r) => {
            children.extend([Some(&**l), Some(&**r)]);
            ("binary", format!(" {}", op.symbol()))
        }
        TExprKind::Block(stmts, _) => {
            children.extend(stmts.iter().map(Some));
            ("block", String::new())
        }
        TExprKind::If(c, t, f) => {
            children.extend([Some(&**c), Some(&**t), f.as_deref()]);
            ("if", String::new())
        }
        TExprKind::While(c, b) => {
            children.extend([Some(&**c), Some(&**b)]);
            ("while", String::new())
        }
        TExprKind::Match {
            scrut,
            local,
            reuse,
            ..
        } => {
            children.push(Some(scrut));
            let kept = reuse.map_or(String::new(), |i| format!(" reuse {i}"));
            ("match", format!(" {local}{kept}"))
        }
        TExprKind::Assert { cond, values, .. } => {
            children.push(Some(cond));
            children.extend(values.iter().map(Some));
            ("assert", String::new())
        }
        TExprKind::MakeClosure {
            func,
            captures,
            tmp,
        } => {
            children.extend(captures.iter().map(Some));
            ("closure", format!(" {} {tmp}", (calls.closure)(*func)))
        }
        TExprKind::CallClosure { callee, args, tmp } => {
            children.push(Some(callee));
            children.extend(args.iter().map(Some));
            ("apply", format!(" {tmp}"))
        }
        TExprKind::Return(x) => {
            children.push(x.as_deref());
            ("return", String::new())
        }
        TExprKind::Break => ("break", String::new()),
        TExprKind::Continue => ("continue", String::new()),
        TExprKind::Spawn {
            callee: f @ (Callee::Pending(_) | Callee::Func(_)),
            args,
            tmp,
        } => {
            children.extend(args.iter().map(Some));
            ("spawn", format!(" {} {tmp}", (calls.function)(*f)))
        }
        TExprKind::Join { task, tmp, cancel } => {
            children.push(Some(task));
            children.extend(cancel.iter().map(|c| Some(&*c.err)));
            ("join", format!(" {tmp}{}", waits(cancel.as_ref())))
        }
        TExprKind::Cancel { task, tmp } => {
            children.push(Some(task));
            ("cancel", format!(" {tmp}"))
        }
        TExprKind::TaskSettle(x) => {
            children.push(Some(x));
            ("settle", String::new())
        }
        TExprKind::TaskFailure(x) => {
            children.push(Some(x));
            ("failure", String::new())
        }
        TExprKind::Cancelled(true) => ("cancelled true", String::new()),
        TExprKind::Cancelled(false) => ("cancelled false", String::new()),
        TExprKind::ChanNew {
            capacity, cap, tmp, ..
        } => {
            children.push(Some(capacity));
            ("chan", format!(" {cap} {tmp}"))
        }
        TExprKind::Send {
            chan,
            value,
            tmps: [a, b, n],
            cancel,
            ..
        } => {
            children.extend([Some(&**chan), Some(&**value), Some(&*cancel.err)]);
            ("send", format!(" {a} {b} {n}{}", waits(Some(cancel))))
        }
        TExprKind::Recv {
            chan,
            tmps: [a, b, n],
            cancel,
            ..
        } => {
            children.extend([Some(&**chan), Some(&*cancel.err)]);
            ("recv", format!(" {a} {b} {n}{}", waits(Some(cancel))))
        }
        TExprKind::Close { chan, tmp, .. } => {
            children.push(Some(chan));
            ("close", format!(" {tmp}"))
        }
        TExprKind::ForChan {
            chan,
            var,
            tmps: [a, b],
            body,
        } => {
            children.extend([Some(&**chan), Some(&**body)]);
            ("each", format!(" {var} {a} {b}"))
        }
        TExprKind::School {
            body,
            list,
            deadline,
        } => {
            children.push(Some(body));
            children.extend(deadline.iter().map(|d| Some(&*d.at)));
            let tmps = deadline
                .iter()
                .map(|d| format!(" {} {}", d.tmps[0], d.tmps[1]));
            ("school", format!(" {list}{}", tmps.collect::<String>()))
        }
        TExprKind::Select {
            arms,
            default,
            cancelled,
            tmps: [a, b],
        } => {
            let mut numbers = String::new();
            for arm in arms {
                children.extend([Some(&arm.chan), Some(&arm.body)]);
                let [ch, value, n] = arm.tmps;
                numbers += &format!(" {} {ch} {value} {n}", u8::from(arm.closed));
            }
            for other in [cancelled, default] {
                children.extend(other.iter().map(|x| Some(&**x)));
                numbers += &format!(" {}", u8::from(other.is_some()));
            }
            ("select", format!("{numbers} {a} {b}"))
        }
        _ => {
            *out += "(other)";
            return;
        }
    };
    let ty = show(types, adts, &[], e.ty);
    let (line, col) = (e.span.line, e.span.col);
    *out += &format!("({}@{line}:{col}:{ty}{}", head.0, head.1);
    let child = |c: Option<&TExpr>, out: &mut String| {
        *out += " ";
        match c {
            Some(c) => dump(types, adts, calls, c, out),
            None => *out += "-",
        }
    };
    for c in children {
        child(c, out);
    }
    if let TExprKind::Match { arms, .. } = &e.kind {
        for arm in arms {
            *out += " [";
            dump_pat(types, adts, &arm.pat, out);
            child(arm.guard.as_ref(), out);
            child(Some(&arm.body), out);
            if let Some(i) = arm.restore {
                *out += &format!(" restore {i}");
            }
            if let Some((i, at)) = arm.put_back {
                *out += &format!(" back {i}.{at}");
            }
            *out += "]";
        }
    }
    if let TExprKind::Block(_, tail) = &e.kind {
        *out += " =>";
        child(tail.as_deref(), out);
    }
    *out += ")";
}

fn dump_pat(types: &Types, adts: &[AdtDef], p: &TPat, out: &mut String) {
    match p {
        TPat::Wild => *out += "_",
        TPat::Bind(i) => *out += &format!("bind {i}"),
        TPat::Int(n) => *out += &format!("int {n}"),
        TPat::Char(c) => *out += &format!("char {c}"),
        TPat::Bool(b) => *out += &format!("bool {b}"),
        TPat::Str(s) => {
            let s = s.replace('\\', "\\\\").replace('\n', "\\n");
            *out += &format!("str {}", s.replace('\r', "\\r"));
        }
        TPat::Ctor { tag, fields } => {
            *out += "(ctor ";
            *out += &tag.map_or("-".to_string(), |t| t.to_string());
            for (sub, ty) in fields {
                *out += " ";
                dump_pat(types, adts, sub, out);
                *out += &format!(":{}", show(types, adts, &[], *ty));
            }
            *out += ")";
        }
    }
}
