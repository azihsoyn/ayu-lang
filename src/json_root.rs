//! Delay building a JSON tree for paths of field and item lookups.
//! Run before ownership analysis so extracted values have ordinary lifetimes.
use crate::error::Span;
use crate::typeck::{
    Callee, TArm, TExpr, TExprKind as E, TPat, TProgram, for_each_child, for_each_child_ref,
};
use crate::types::Ty;

struct Root {
    parse: usize,
    read: usize,
    presence_root: Option<usize>,
    presence: Vec<(usize, usize)>,
    result: Ty,
    root: Ty,
    value: Ty,
    child: Ty,
    methods: Vec<(usize, usize, usize)>,
}

pub fn lower(prog: &mut TProgram) {
    let find = |name: &str| prog.funcs.iter().position(|f| f.name == name);
    let (Some(parse), Some(read), Some(get), Some(item)) = (
        find("std/json.parse"),
        find("std/json:read_root"),
        find("std/json:root_get"),
        find("std/json:root_item"),
    ) else {
        return;
    };
    let (Some(child_get), Some(child_item)) =
        (find("std/json:child_get"), find("std/json:child_item"))
    else {
        return;
    };
    let presence_root = find("std/json:presence_root");
    let present = find("std/json:present_child");
    let absent = find("std/json:absent_child");
    let presence = prog
        .funcs
        .iter()
        .enumerate()
        .filter_map(|(id, f)| {
            if !f.prelude {
                return None;
            }
            match f.name.split('[').next()? {
                "option_is_some" => Some((id, present?)),
                "option_is_none" => Some((id, absent?)),
                _ => None,
            }
        })
        .collect();
    let root = prog.funcs[get].params[0];
    let mut methods = Vec::new();
    for (name, target, child) in [
        ("std/json:Value.get", get, child_get),
        ("std/json:Value.item", item, child_item),
    ] {
        if let Some(id) = find(name) {
            methods.push((id, target, child));
        }
    }
    let Some(&(method, _, _)) = methods.first() else {
        return;
    };
    let plan = Root {
        parse,
        read,
        presence_root,
        presence,
        result: prog.funcs[read].ret,
        child: prog.funcs[child_get].ret,
        root,
        value: prog.funcs[method].params[0],
        methods,
    };
    // Normalize direct lookups before analyzing which values escape.
    let eligible = |f: &crate::typeck::TFunc| !f.name.starts_with("std/") && f.ensures.is_empty();
    for f in prog.funcs.iter_mut().filter(|f| eligible(f)) {
        if f.local_names
            .iter()
            .any(|(name, _, _)| name.as_deref() == Some("?tried"))
        {
            plan.direct(&mut f.body, &|id| {
                matches!(f.local_names.get(id as usize), Some((Some(name), _, false)) if name == "?tried")
            });
        }
    }
    for f in &mut prog.funcs {
        if !eligible(f) {
            continue;
        }
        plan.walk(
            &mut f.body,
            f.params.len() as u32,
            &mut f.locals,
            &f.local_names,
        );
    }
}

// Local numbers are unique within a function. Stage type changes alongside
// the copied arm so a failed rewrite leaves all of its bindings unchanged.
struct Path {
    bindings: Vec<(u32, Ty)>,
    reads: Vec<(u32, Option<String>)>,
    needs_value: bool,
}

impl Root {
    // Every rewritten root must be a local with at least one lookup.
    fn valid_path(&self, path: &Path, params: u32) -> bool {
        path.bindings.iter().all(|(l, t)| {
            *l >= params && (*t != self.root || path.reads.iter().any(|(id, _)| id == l))
        })
    }

    fn reader(&self, needs_value: bool) -> usize {
        if needs_value {
            self.read
        } else {
            self.presence_root.unwrap_or(self.read)
        }
    }

    fn receiver(&self, e: &TExpr, path: &Path) -> Option<u32> {
        if let E::Call(Callee::Func(_), args) = &e.kind
            && let [receiver, _] = args.as_slice()
            && let E::Local(id) = receiver.kind
            && path.bindings.contains(&(id, self.root))
        {
            Some(id)
        } else {
            None
        }
    }

    fn lookup(&self, e: &mut TExpr, path: &mut Path, id: u32, keep_path: bool) -> bool {
        let E::Call(Callee::Func(g), args) = &mut e.kind else {
            return false;
        };
        let Some(&(_, leaf, child)) = self.methods.iter().find(|(from, _, _)| from == g) else {
            return false;
        };
        // Array positions require a scan. Only distinct literal field names
        // can repeat a lookup on the same parent without rebuilding a child.
        let key = match &args[1].kind {
            E::Str(s) => Some(s.clone()),
            _ => None,
        };
        if path
            .reads
            .iter()
            .any(|(l, k)| *l == id && (k.is_none() || key.is_none() || *k == key))
        {
            return false;
        }
        path.reads.push((id, key));
        path.needs_value |= !keep_path;
        *g = if keep_path { child } else { leaf };
        args[0].ty = self.root;
        if keep_path {
            e.ty = self.child;
        }
        self.replace(&mut args[1], path)
    }

    // Only an unguarded Some(binding) or Some(_) can change its payload
    // without changing which arm matches.
    fn payload<'a>(&self, arms: &'a mut [TArm]) -> Option<(&'a mut TPat, &'a mut Ty)> {
        if arms.len() != 2
            || arms.iter().any(|a| a.guard.is_some())
            || !arms
                .iter()
                .any(|a| matches!(a.pat, TPat::Ctor { tag: Some(0), .. }))
        {
            return None;
        }
        let arm = arms
            .iter_mut()
            .find(|a| matches!(a.pat, TPat::Ctor { tag: Some(1), .. }))?;
        let TPat::Ctor { fields, .. } = &mut arm.pat else {
            return None;
        };
        let [(pat, ty)] = fields.as_mut_slice() else {
            return None;
        };
        (matches!(pat, TPat::Bind(_) | TPat::Wild) && *ty == self.value).then_some((pat, ty))
    }

    fn replace(&self, e: &mut TExpr, path: &mut Path) -> bool {
        if let Some(id) = self.receiver(e, path) {
            return self.lookup(e, path, id, false);
        }
        match &mut e.kind {
            E::Call(Callee::Func(g), args) if args.len() == 1 => {
                if let Some(parent) = self.receiver(&args[0], path)
                    && let Some(&(_, target)) = self.presence.iter().find(|(id, _)| id == g)
                {
                    if !self.lookup(&mut args[0], path, parent, true) {
                        return false;
                    }
                    *g = target;
                    return true;
                }
            }
            E::While(..) | E::ForChan { .. } => return false,
            E::Local(l) | E::SetLocal(l, _) if path.bindings.contains(&(*l, self.root)) => {
                return false;
            }
            E::Match {
                scrut, local, arms, ..
            } if self.receiver(scrut, path).is_some() => {
                let Some(parent) = self.receiver(scrut, path) else {
                    return false;
                };
                if let Some((pat, ty)) = self.payload(arms) {
                    if !self.lookup(scrut, path, parent, true) {
                        return false;
                    }
                    *ty = self.root;
                    if let TPat::Bind(id) = pat {
                        path.bindings.push((*id, self.root));
                    }
                    path.bindings.push((*local, self.child));
                    return arms.iter_mut().all(|a| self.replace(&mut a.body, path));
                }
            }
            _ => {}
        }
        let mut ok = true;
        for_each_child(e, &mut |c| ok = ok && self.replace(c, path));
        ok
    }

    // A let binding of json.parse(text)? has the block and match that
    // try_then emits. Keep the return on error and change only the success
    // payload and its users. A var can be assigned outside this block.
    fn tried(
        &self,
        e: &mut TExpr,
        params: u32,
        locals: &mut [Ty],
        names: &[(Option<String>, Span, bool)],
    ) {
        let E::Block(stmts, tail) = &mut e.kind else {
            return;
        };
        for i in 0..stmts.len() {
            let (head, rest) = stmts.split_at_mut(i + 1);
            let E::SetLocal(bound, init) = &mut head[i].kind else {
                continue;
            };
            if init.ty != self.value
                || *bound < params
                || !matches!(names.get(*bound as usize), Some((Some(_), _, false)))
            {
                continue;
            }
            let E::Block(set, Some(m)) = &mut init.kind else {
                continue;
            };
            let [
                TExpr {
                    kind: E::SetLocal(tmp, call),
                    ..
                },
            ] = set.as_mut_slice()
            else {
                continue;
            };
            let E::Call(Callee::Func(g), _) = &mut call.kind else {
                continue;
            };
            // A source block can have the same shape but use its saved
            // Result again in the error arm. Only ? owns this temporary.
            if *g != self.parse
                || !matches!(names.get(*tmp as usize), Some((Some(name), _, false)) if name == "?tried")
            {
                continue;
            }
            let E::Match {
                scrut, local, arms, ..
            } = &mut m.kind
            else {
                continue;
            };
            let [ok, err] = arms.as_mut_slice() else {
                continue;
            };
            if !matches!(scrut.kind, E::Local(t) if t == *tmp)
                || ok.guard.is_some()
                || err.guard.is_some()
                || !matches!(err.pat, TPat::Ctor { tag: Some(1), .. })
                || !matches!(err.body.kind, E::Return(_))
            {
                continue;
            }
            let TPat::Ctor {
                tag: Some(0),
                fields,
            } = &mut ok.pat
            else {
                continue;
            };
            let [(TPat::Bind(id), ty)] = fields.as_mut_slice() else {
                continue;
            };
            if *ty != self.value
                || !matches!(ok.body.kind, E::Local(l) if l == *id)
                || *tmp < params
                || *id < params
                || *local < params
            {
                continue;
            }

            let mut path = Path {
                bindings: vec![(*bound, self.root)],
                reads: Vec::new(),
                needs_value: false,
            };
            let mut body = rest.to_vec();
            let mut end = tail.clone();
            if !body.iter_mut().all(|x| self.replace(x, &mut path))
                || !end.as_mut().is_none_or(|x| self.replace(x, &mut path))
                || !self.valid_path(&path, params)
            {
                continue;
            }
            *g = self.reader(path.needs_value);
            call.ty = self.result;
            scrut.ty = self.result;
            *ty = self.root;
            ok.body.ty = self.root;
            m.ty = self.root;
            init.ty = self.root;
            for (l, t) in path.bindings.into_iter().chain([
                (*tmp, self.result),
                (*local, self.result),
                (*id, self.root),
            ]) {
                locals[(l - params) as usize] = t;
            }
            rest.swap_with_slice(&mut body);
            *tail = end;
        }
    }

    fn project_child(
        &self,
        init: &mut TExpr,
        local: u32,
        arms: &mut Vec<TArm>,
        params: u32,
        locals: &mut [Ty],
    ) -> bool {
        // The inner match on json.parse(s)?.get(key) has already
        // been lowered. Keep the selected child on the tape if the outer
        // arms only project from it. The error arm must leave the function.
        if let E::Match {
            scrut: source,
            arms: inner,
            ..
        } = &mut init.kind
            && let E::Call(Callee::Func(reader), _) = &mut source.kind
            && *reader == self.read
            && let [ok, err] = inner.as_mut_slice()
            && matches!(err.body.kind, E::Return(_))
            && let E::Call(Callee::Func(leaf), _) = &mut ok.body.kind
            && let Some(&(_, _, child)) = self.methods.iter().find(|(_, target, _)| target == leaf)
            && local >= params
        {
            let mut projected = arms.clone();
            let Some((pat, ty)) = self.payload(&mut projected) else {
                return false;
            };
            let mut path = Path {
                bindings: Vec::new(),
                reads: Vec::new(),
                needs_value: false,
            };
            *ty = self.root;
            if let TPat::Bind(id) = pat {
                path.bindings.push((*id, self.root));
            }
            if !projected
                .iter_mut()
                .all(|a| self.replace(&mut a.body, &mut path))
                || !self.valid_path(&path, params)
            {
                return false;
            }
            *arms = projected;
            for (l, t) in path.bindings {
                locals[(l - params) as usize] = t;
            }
            locals[(local - params) as usize] = self.child;
            *reader = self.reader(path.needs_value);
            *leaf = child;
            ok.body.ty = self.child;
            init.ty = self.child;
            return true;
        }
        false
    }

    // A named lookup can use the same projection as a direct match.
    // Leave the initializer in place so intervening effects keep their order.
    fn named_child(
        &self,
        e: &mut TExpr,
        params: u32,
        locals: &mut [Ty],
        names: &[(Option<String>, Span, bool)],
    ) {
        fn count_uses(e: &TExpr, id: u32, n: &mut usize) {
            if matches!(e.kind, E::Local(l) | E::SetLocal(l, _) if l == id) {
                *n += 1;
            }
            if *n < 2 {
                for_each_child_ref(e, &mut |x| count_uses(x, id, n));
            }
        }
        let E::Block(stmts, tail) = &mut e.kind else {
            return;
        };
        for i in 0..stmts.len() {
            let (head, rest) = stmts.split_at_mut(i + 1);
            let E::SetLocal(bound, init) = &mut head[i].kind else {
                continue;
            };
            if *bound < params || !matches!(names.get(*bound as usize), Some((Some(_), _, false))) {
                continue;
            }
            let E::Match { scrut, .. } = &init.kind else {
                continue;
            };
            if !matches!(scrut.kind, E::Call(Callee::Func(g), _) if g == self.read) {
                continue;
            }
            let mut uses = 0;
            for x in rest.iter().chain(tail.as_deref()) {
                count_uses(x, *bound, &mut uses);
            }
            if uses != 1 {
                continue;
            }
            for x in rest.iter_mut().chain(tail.as_deref_mut()) {
                if self.match_use(x, *bound, init, params, locals) {
                    locals[(*bound - params) as usize] = self.child;
                    break;
                }
            }
        }
    }

    fn match_use(
        &self,
        e: &mut TExpr,
        id: u32,
        init: &mut TExpr,
        params: u32,
        locals: &mut [Ty],
    ) -> bool {
        if matches!(e.kind, E::While(..) | E::ForChan { .. }) {
            return false;
        }
        if let E::Match {
            scrut, local, arms, ..
        } = &mut e.kind
            && matches!(scrut.kind, E::Local(l) if l == id)
        {
            if !self.project_child(init, *local, arms, params, locals) {
                return false;
            }
            scrut.ty = self.child;
            return true;
        }
        let mut found = false;
        for_each_child(e, &mut |x| {
            found = found || self.match_use(x, id, init, params, locals)
        });
        found
    }

    fn walk(
        &self,
        e: &mut TExpr,
        params: u32,
        locals: &mut [Ty],
        names: &[(Option<String>, Span, bool)],
    ) {
        for_each_child(e, &mut |x| self.walk(x, params, locals, names));
        self.tried(e, params, locals, names);
        self.named_child(e, params, locals, names);
        let E::Match {
            scrut, local, arms, ..
        } = &mut e.kind
        else {
            return;
        };
        if self.project_child(scrut, *local, arms, params, locals) {
            return;
        }
        let E::Call(Callee::Func(g), _) = &mut scrut.kind else {
            return;
        };
        if *g != self.parse || arms.len() != 2 || arms.iter().any(|a| a.guard.is_some()) {
            return;
        }
        let [ok, err] = arms.as_mut_slice() else {
            return;
        };
        if !matches!(err.pat, TPat::Ctor { tag: Some(1), .. }) {
            return;
        }
        let TPat::Ctor {
            tag: Some(0),
            fields,
        } = &mut ok.pat
        else {
            return;
        };
        let [(TPat::Bind(id), ty)] = fields.as_mut_slice() else {
            return;
        };
        if *ty != self.value || *id < params || *local < params {
            return;
        }
        // Keep the original arm if the root escapes or another use needs
        // the whole tree. The error arm has the same payload in both results.
        let mut body = ok.body.clone();
        let mut path = Path {
            bindings: vec![(*id, self.root)],
            reads: Vec::new(),
            needs_value: false,
        };
        if !self.replace(&mut body, &mut path) || !self.valid_path(&path, params) {
            return;
        }
        ok.body = body;
        *ty = self.root;
        for (l, t) in path.bindings {
            locals[(l - params) as usize] = t;
        }
        locals[(*local - params) as usize] = self.result;
        scrut.ty = self.result;
        // Only presence checks can always skip building the selected subtree.
        *g = self.reader(path.needs_value);
    }

    // Turn json.parse(s)?.get(key) into a match on the parse with
    // v.get(key) in its success arm. This exposes the same paths to walk
    // as a hand-written match. The key still runs once, after success.
    fn direct(&self, e: &mut TExpr, tried: &impl Fn(u32) -> bool) {
        self.lift_lookup(e, tried);
        for_each_child(e, &mut |child| self.direct(child, tried));
    }

    fn lift_lookup(&self, e: &mut TExpr, tried: &impl Fn(u32) -> bool) {
        let ty = e.ty;
        let span = e.span;
        let E::Call(Callee::Func(outer), args) = &e.kind else {
            return;
        };
        // Keep an enclosing is_some or is_none in the arm too.
        let predicate =
            (args.len() == 1 && self.presence.iter().any(|(id, _)| id == outer)).then_some(*outer);
        let lookup = if predicate.is_some() {
            let E::Call(_, args) = &mut e.kind else {
                unreachable!()
            };
            &mut args[0]
        } else {
            &mut *e
        };
        let E::Call(Callee::Func(method), args) = &mut lookup.kind else {
            return;
        };
        if !self.methods.iter().any(|(id, _, _)| id == method) {
            return;
        }
        let [receiver, key] = args.as_mut_slice() else {
            return;
        };
        let E::Block(steps, Some(result)) = &mut receiver.kind else {
            return;
        };
        let [step] = steps.as_mut_slice() else { return };
        let E::SetLocal(tmp, parse) = &mut step.kind else {
            return;
        };
        if !tried(*tmp) || !matches!(parse.kind, E::Call(Callee::Func(g), _) if g == self.parse) {
            return;
        }
        let E::Match { scrut, arms, .. } = &mut result.kind else {
            return;
        };
        let [ok, err] = arms.as_mut_slice() else {
            return;
        };
        if !matches!(scrut.kind, E::Local(id) if id == *tmp)
            || !matches!(ok.body.kind, E::Local(_))
            || !matches!(err.body.kind, E::Return(_))
            || ok.guard.is_some()
            || err.guard.is_some()
        {
            return;
        }
        std::mem::swap(scrut, parse);
        let call = TExpr {
            kind: E::Call(
                Callee::Func(*method),
                vec![ok.body.clone(), std::mem::replace(key, ok.body.clone())],
            ),
            ty: lookup.ty,
            span: lookup.span,
        };
        ok.body = if let Some(pred) = predicate {
            TExpr {
                kind: E::Call(Callee::Func(pred), vec![call]),
                ty,
                span,
            }
        } else {
            call
        };
        e.kind = std::mem::replace(&mut result.kind, E::Unit);
    }
}
