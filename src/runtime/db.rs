//! The `Db` imports: the host side of [`crate::db`], the Postgres driver.

use super::Data;
use super::cancel::Cancel;
use super::memory::{link_take, string_arg};
use super::record::{blocking_leaving_call, left, value};
use crate::replay::{Arg, Asked};
use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

/// Links the `ayu:db` imports.
pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> Result<()> {
    let e = |e: wasmtime::Error| anyhow!("{e}");
    // `Db`: pools and transactions are handles; every call leaves its rows
    // or its error (JSON) for `take`, and is recorded like the others.
    // Every call may wait (for the database, or a connection of the pool),
    // so it is a blocking one.
    fn db_left(r: Result<i64, crate::db::DbError>) -> crate::replay::Outcome {
        match r {
            Ok(n) => value(n),
            Err(e) => left(Err(e.text())),
        }
    }
    linker
        .func_wrap(
            "ayu:db",
            "open",
            move |mut caller: Caller<'_, T>, url: i32, options: i32| -> wasmtime::Result<i64> {
                let url = string_arg(&mut caller, url);
                let options = string_arg(&mut caller, options);
                // Checked in the call, so that a refusal is recorded (SPEC §16).
                let peers = caller.data_mut().host().peers();
                blocking_leaving_call(
                    &mut caller,
                    "db.open",
                    (url, options, peers),
                    |(url, options, _)| Asked::new(&[Arg::Url(url), Arg::Text(options)]),
                    |(url, options, peers)| {
                        db_left(crate::db::open(url, options, peers.as_deref()))
                    },
                )
            },
        )
        .map_err(e)?;
    for (name, call) in [("query", "db.query"), ("exec", "db.exec")] {
        linker
            .func_wrap(
                "ayu:db",
                name,
                move |mut caller: Caller<'_, T>,
                      h: i64,
                      sql: i32,
                      params: i32|
                      -> wasmtime::Result<i64> {
                    let sql = string_arg(&mut caller, sql);
                    let params = string_arg(&mut caller, params);
                    let cancel = Cancel::of(&mut caller);
                    let asked = |(sql, params, _): &(String, String, Cancel)| {
                        Asked::new(&[Arg::Int(h), Arg::Text(sql), Arg::Text(params)])
                    };
                    let input = (sql, params, cancel);
                    blocking_leaving_call(&mut caller, call, input, asked, move |input| {
                        let (sql, params, cancel) = input;
                        let is_set = || cancel.is_set();
                        let cancelled: crate::db::Cancelled = cancel.possible().then_some(&is_set);
                        if name == "query" {
                            match crate::db::query(h, sql, params, cancelled) {
                                Ok(rows) => left(Ok(rows.into_bytes())),
                                Err(e) => left(Err(e.text())),
                            }
                        } else {
                            db_left(crate::db::exec(h, sql, params, cancelled))
                        }
                    })
                },
            )
            .map_err(e)?;
    }
    for (name, call) in [
        ("begin", "db.begin"),
        ("commit", "db.commit"),
        ("rollback", "db.rollback"),
        ("close", "db.close"),
    ] {
        linker
            .func_wrap(
                "ayu:db",
                name,
                move |mut caller: Caller<'_, T>, h: i64| -> wasmtime::Result<i64> {
                    // Only `begin` stops in a cancelled task: ending a
                    // transaction, or a pool, is the clean-up its error
                    // path does.
                    let cancel = Cancel::of(&mut caller);
                    let task = caller.data_mut().host().task.0;
                    blocking_leaving_call(
                        &mut caller,
                        call,
                        cancel,
                        |_| Asked::new(&[Arg::Int(h)]),
                        move |cancel| {
                            let is_set = || cancel.is_set();
                            let cancelled: crate::db::Cancelled =
                                cancel.possible().then_some(&is_set);
                            db_left(match name {
                                "begin" => crate::db::begin(h, cancelled, task),
                                "commit" => crate::db::end(h, true),
                                "rollback" => crate::db::end(h, false),
                                _ => crate::db::close(h),
                            })
                        },
                    )
                },
            )
            .map_err(e)?;
    }
    link_take(linker, "ayu:db")
}
