//! Where the elements a page's `$for` goes over come from: a part in a row
//! (`$for r in self.shown key r.id { ${r.view()} }`) is put back in the list
//! that holds it, which may not be the one that is shown.

use crate::ast::{Block, Expr, ExprKind, Stmt};

/// The methods of an array whose elements are the array's own.
const KEEP: [&str; 7] = [
    "filter", "reverse", "skip", "sort", "sort_by", "take", "window",
];

/// The list that holds the elements of `list`, as a way from a variable
/// through fields (`self.rows`), seen through the `let`s of `body` and the
/// methods that only choose or order elements. `None` where it is worked out
/// in another way.
pub(crate) fn source(list: &Expr, body: &Expr) -> Option<Expr> {
    let mut lets = Vec::new();
    body.clone().walk_mut(&mut |e| {
        if let ExprKind::Block(b)
        | ExprKind::If(_, b, _)
        | ExprKind::While(_, _, b)
        | ExprKind::For(_, _, b) = &e.kind
        {
            of_block(b, &mut lets);
        }
    });
    from(list, &lets, 0)
}

/// A list, and the one that holds its elements, as `?of(shown, self.rows)`:
/// where the `let`s that say so are not beside it ([`traced`]).
pub(crate) const OF: &str = "?of";

/// `e`, of the function `body`, for code that does not have the `let`s of
/// `body` as they are written: each list that a `$for` in `e` goes over by a
/// key says which one holds its elements, where a `let` does.
pub(crate) fn traced(e: &Expr, body: &Expr) -> Expr {
    let mut e = e.clone();
    e.walk_mut(&mut |x| {
        if let ExprKind::Call(f, xs) = &mut x.kind
            && f == "std/html.each"
            && let [list, each] = xs.as_mut_slice()
            && let ExprKind::Lambda { body: page, .. } = &each.kind
            && matches!(&page.kind, ExprKind::Call(k, _) if k == "std/html.keyed")
            && let Some(all) = source(list, body)
            && from(list, &Vec::new(), 0).and_then(|l| way(&l)) != way(&all)
        {
            let span = list.span;
            *list = Expr {
                kind: ExprKind::Call(OF.into(), vec![list.clone(), all]),
                span,
            };
        }
    });
    e
}

/// `self.rows`, as it is written.
fn way(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Var(v) => Some(v.clone()),
        ExprKind::Field(x, f) => Some(format!("{}.{f}", way(x)?)),
        _ => None,
    }
}

/// Each `let` of a function, and its value; none for a `var`.
type Lets = Vec<(String, Option<Expr>)>;

fn of_block(b: &Block, out: &mut Lets) {
    for s in &b.stmts {
        if let Stmt::Let {
            name,
            value,
            mutable,
            ..
        } = s
        {
            out.push((name.clone(), (!mutable).then(|| value.clone())));
        }
    }
}

fn from(e: &Expr, lets: &Lets, depth: usize) -> Option<Expr> {
    // (`let xs = xs.filter(...)`, of a parameter `xs`, would go round.)
    if depth > 32 {
        return None;
    }
    match &e.kind {
        ExprKind::Call(f, xs) if f == OF => xs.get(1).cloned(),
        ExprKind::Var(n) => {
            let mut named = lets.iter().filter(|(l, _)| l == n);
            match (named.next(), named.next()) {
                (None, _) => Some(e.clone()),
                (Some((_, value)), None) => from(value.as_ref()?, lets, depth + 1),
                _ => None,
            }
        }
        ExprKind::Field(of, name) => Some(Expr {
            kind: ExprKind::Field(Box::new(from(of, lets, depth + 1)?), name.clone()),
            span: e.span,
        }),
        ExprKind::Method(of, m, _) if KEEP.contains(&m.as_str()) => from(of, lets, depth + 1),
        ExprKind::Block(b) if b.stmts.is_empty() => from(b.tail.as_deref()?, lets, depth + 1),
        _ => None,
    }
}
