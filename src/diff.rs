//! `ayu diff`: what changed in behavior between two versions of a program.
//!
//! Functions are matched by name. For each pair of pure functions with the
//! same signature, the verifier asks the solver whether there are arguments
//! both versions accept on which they differ: one fails and the other does
//! not, or both return and the results are not equal ([`verify::relate`]).
//! A function that calls another is compared assuming the callee behaves
//! the same in both versions; the callee is compared on its own, so the
//! report as a whole covers both.
//!
//! What is not compared, and said so: functions with capabilities (their
//! behavior is the effects they perform; a replay against a recording
//! will compare those), functions whose signature changed, and what the
//! verifier does not model.

use crate::typeck::{SigInfo, TFunc, TProgram};
use crate::verify::{self, Relation};

/// What became of one function.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Proved to behave the same.
    Same,
    /// Arguments on which the versions differ, and what each does.
    Different {
        args: Vec<(String, String)>,
        old: String,
        new: String,
    },
    /// Its parameters, result or capabilities changed: (old, new).
    Signature(String, String),
    /// Same signature, other `requires` or `ensures`; its body is compared
    /// too, under both versions' `requires`.
    Contract {
        old: String,
        new: String,
        body: Box<Change>,
    },
    Added,
    Removed,
    /// Not compared, and why.
    Unchecked(String),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub func: String,
    pub change: Change,
}

impl Entry {
    /// One line, as `ayu diff` prints it.
    pub fn describe(&self) -> String {
        let f = &self.func;
        match &self.change {
            Change::Contract { old, new, body } => format!(
                "contract changed: '{f}': {old} -> {new}; {}",
                Entry {
                    func: f.clone(),
                    change: (**body).clone()
                }
                .describe()
            ),
            Change::Same => format!("same: '{f}'"),
            Change::Different { args, old, new } => {
                let args: Vec<String> = args.iter().map(|(n, v)| format!("{n} = {v}")).collect();
                let when = if args.is_empty() {
                    String::new()
                } else {
                    format!(" when {}", args.join(", "))
                };
                format!("different: '{f}'{when}: the old version {old}, the new one {new}")
            }
            Change::Signature(old, new) => format!("signature changed: {old} -> {new}"),
            Change::Added => format!("added: '{f}'"),
            Change::Removed => format!("removed: '{f}'"),
            Change::Unchecked(why) => format!("not compared: '{f}': {why}"),
        }
    }

    /// The entry as a JSON object.
    pub fn json(&self) -> String {
        use crate::json::quote;
        fn fields(c: &Change) -> String {
            use crate::json::quote;
            match c {
                Change::Same => r#""change":"same""#.into(),
                Change::Different { args, old, new } => {
                    let args: Vec<String> = args
                        .iter()
                        .map(|(n, v)| format!(r#"{{"name":{},"value":{}}}"#, quote(n), quote(v)))
                        .collect();
                    format!(
                        r#""change":"different","arguments":[{}],"old":{},"new":{}"#,
                        args.join(","),
                        quote(old),
                        quote(new)
                    )
                }
                Change::Signature(old, new) => format!(
                    r#""change":"signature_changed","old":{},"new":{}"#,
                    quote(old),
                    quote(new)
                ),
                Change::Contract { old, new, body } => format!(
                    r#""change":"contract_changed","old":{},"new":{},"body":{{{}}}"#,
                    quote(old),
                    quote(new),
                    fields(body)
                ),
                Change::Added => r#""change":"added""#.into(),
                Change::Removed => r#""change":"removed""#.into(),
                Change::Unchecked(why) => {
                    format!(r#""change":"unchecked","reason":{}"#, quote(why))
                }
            }
        }
        format!(
            r#"{{"function":{},{}}}"#,
            quote(&self.func),
            fields(&self.change)
        )
    }

    /// Whether the entry is a change in behavior (or might be).
    pub fn changed(&self) -> bool {
        !matches!(self.change, Change::Same)
    }
}

/// Compares every function of the two programs (the prelude's and tests
/// aside), in the new program's order, then those removed.
pub fn compare(old: &TProgram, new: &TProgram) -> Result<Vec<Entry>, String> {
    let prelude = prelude_names();
    let ours = |p: &'_ TProgram| -> Vec<SigInfo> {
        p.signatures
            .iter()
            .filter(|s| !prelude.contains(&s.name))
            .cloned()
            .collect()
    };
    let (olds, news) = (ours(old), ours(new));
    let mut out = Vec::new();
    for nsig in &news {
        let name = &nsig.name;
        let Some(osig) = olds.iter().find(|s| &s.name == name) else {
            out.push(Entry {
                func: name.clone(),
                change: Change::Added,
            });
            continue;
        };
        let change = compare_one(old, osig, new, nsig)?;
        out.push(Entry {
            func: name.clone(),
            change,
        });
    }
    for sig in &olds {
        if !news.iter().any(|s| s.name == sig.name) {
            out.push(Entry {
                func: sig.name.clone(),
                change: Change::Removed,
            });
        }
    }
    Ok(out)
}

/// What the prelude's traits declare is in every program's signatures:
/// the names an empty program has.
fn prelude_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        crate::check("")
            .map(|p| p.signatures.into_iter().map(|s| s.name).collect())
            .unwrap_or_default()
    })
}

/// A signature without its contract: `fn f(x: Int) -> Int with Net`.
fn shape(sig: &SigInfo) -> (&str, &str) {
    let text = sig.signature.as_str();
    let cut = [" requires ", " ensures "]
        .iter()
        .filter_map(|k| text.find(k))
        .min()
        .unwrap_or(text.len());
    (&text[..cut], text[cut..].trim())
}

fn compare_one(
    old: &TProgram,
    osig: &SigInfo,
    new: &TProgram,
    nsig: &SigInfo,
) -> Result<Change, String> {
    let ((oshape, ocontract), (nshape, ncontract)) = (shape(osig), shape(nsig));
    if oshape != nshape {
        return Ok(Change::Signature(oshape.to_string(), nshape.to_string()));
    }
    let body = compare_bodies(old, new, &nsig.name, !nsig.effects.is_empty())?;
    if ocontract != ncontract {
        let show = |c: &str| {
            if c.is_empty() {
                "(none)".to_string()
            } else {
                c.to_string()
            }
        };
        return Ok(Change::Contract {
            old: show(ocontract),
            new: show(ncontract),
            body: Box::new(body),
        });
    }
    Ok(body)
}

/// The compiled instance of the program's function `name`: none for a
/// generic function, which has instances only where it is used.
pub(crate) fn instance(p: &TProgram, name: &str) -> Option<usize> {
    p.funcs
        .iter()
        .position(|f: &TFunc| f.name == name && !f.closure && !f.prelude && f.test.is_none())
}

fn compare_bodies(
    old: &TProgram,
    new: &TProgram,
    name: &str,
    effects: bool,
) -> Result<Change, String> {
    if effects {
        return Ok(Change::Unchecked(
            "it has capabilities; its behavior is the effects it performs".into(),
        ));
    }
    let (Some(fo), Some(fnew)) = (instance(old, name), instance(new, name)) else {
        // A generic function has instances only where it is used.
        return Ok(Change::Unchecked(
            "it is generic, or not compiled, so there is no instance to compare".into(),
        ));
    };
    Ok(match verify::relate(old, fo, new, fnew)? {
        Relation::Same => Change::Same,
        Relation::Different { args, old, new } => Change::Different { args, old, new },
        Relation::Unchecked(why) => Change::Unchecked(why),
    })
}
