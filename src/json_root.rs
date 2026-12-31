//! Delay building a JSON tree when the sole read of a successful parse
//! projects one child. Run before ownership analysis, so the tape and the
//! projected value follow the normal borrowing and release rules.
use crate::typeck::{Callee, TExpr, TExprKind as E, TPat, TProgram, for_each_child};
use crate::types::Ty;

struct Root {
    parse: usize,
    read: usize,
    result: Ty,
    root: Ty,
    value: Ty,
    methods: Vec<(usize, usize)>,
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
    let root = prog.funcs[get].params[0];
    let mut methods = Vec::new();
    for (name, target) in [("std/json:Value.get", get), ("std/json:Value.item", item)] {
        if let Some(id) = find(name) {
            methods.push((id, target));
        }
    }
    let Some(&(method, _)) = methods.first() else {
        return;
    };
    let plan = Root {
        parse,
        read,
        result: prog.funcs[read].ret,
        root,
        value: prog.funcs[method].params[0],
        methods,
    };
    for f in &mut prog.funcs {
        if f.name.starts_with("std/") || !f.ensures.is_empty() {
            continue;
        }
        plan.walk(&mut f.body, f.params.len() as u32, &mut f.locals);
    }
}

impl Root {
    fn replace(&self, e: &mut TExpr, id: u32, reads: &mut usize) -> bool {
        match &mut e.kind {
            // An item lookup walks the tape. Repeated reads could turn a
            // traversal quadratic, or build the same child many times.
            E::While(..) | E::ForChan { .. } => return false,
            E::Local(l) | E::SetLocal(l, _) if *l == id => return false,
            E::Call(Callee::Func(g), xs)
                if xs.len() == 2 && matches!(xs[0].kind, E::Local(l) if l == id) =>
            {
                let Some((_, to)) = self.methods.iter().find(|(from, _)| from == g) else {
                    return false;
                };
                *g = *to;
                xs[0].ty = self.root;
                *reads += 1;
                return self.replace(&mut xs[1], id, reads);
            }
            _ => {}
        }
        let mut ok = true;
        for_each_child(e, &mut |x| ok = ok && self.replace(x, id, reads));
        ok
    }

    fn walk(&self, e: &mut TExpr, params: u32, locals: &mut [Ty]) {
        for_each_child(e, &mut |x| self.walk(x, params, locals));
        let E::Match {
            scrut, local, arms, ..
        } = &mut e.kind
        else {
            return;
        };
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
        let mut reads = 0;
        if !self.replace(&mut body, *id, &mut reads) || reads != 1 {
            return;
        }
        ok.body = body;
        *ty = self.root;
        locals[(*id - params) as usize] = self.root;
        locals[(*local - params) as usize] = self.result;
        scrut.ty = self.result;
        *g = self.read;
    }
}
