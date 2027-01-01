// Tasks, channels, select, cancellation, and the scheduler that explores their orderings.
mod common;
use common::*;

// -------------------------------------------------------------- threads

#[test]
fn example_spawn() {
    assert_eq!(
        printed(&example("spawn")),
        vec![75025, 46368, 0, 17710, 17711]
    );
}

#[test]
fn spawn_runs_calls_on_threads() {
    assert_eq!(call(THREADS, "par", &[20]), Some(6765 + 4181));
    assert_eq!(call(THREADS, "nested", &[10]), Some(56));
    assert_eq!(call(THREADS, "generic", &[]), Some(42));
    assert_eq!(call(THREADS, "values", &[]), Some(1));
    assert_eq!(call(THREADS, "heap", &[]), Some(25));
    assert_eq!(call(THREADS, "many", &[]), Some(39 * 40 / 2));
}

#[test]
fn a_failing_task_fails_the_run() {
    let err = run_err(THREADS, "child_fails", &[]);
    assert!(
        err.starts_with("precondition failed at 3:15: 'pos' requires n > 0"),
        "{err}"
    );
}

#[test]
fn functions_wait_for_the_tasks_they_spawn() {
    assert_eq!(call(THREADS, "unjoined", &[]), Some(7));
    // A failure in a task nobody joins reaches the function that spawned it.
    let err = run_err(THREADS, "unjoined_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    // Many finished tasks are pruned as the loop goes.
    assert_eq!(call(THREADS, "many_unjoined", &[2000]), Some(2000));
}

#[test]
fn a_returned_task_is_handed_to_the_caller() {
    assert_eq!(call(THREADS, "handed_over", &[]), Some(11));
    // The caller adopts it, so its failure is not lost.
    let err = run_err(THREADS, "handed_over_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
}

#[test]
fn school_blocks() {
    assert_eq!(call(THREADS, "school_value", &[]), Some(16));
    let err = run_err(THREADS, "school_fails", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    assert_eq!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int with Spawn { school { return 1 } }"),
        "2:41: `return` inside a `school` block is not supported yet; let the block end instead"
    );
}

#[test]
fn try_join_turns_a_failure_into_a_value() {
    assert_eq!(call(THREADS, "caught", &[5]), Some(5));
    assert_eq!(call(THREADS, "caught", &[0]), Some(-1));
    // The same result again; the school does not throw a handled failure.
    assert_eq!(call(THREADS, "caught_twice", &[]), Some(-2));
    // `join` still fails with it.
    let err = run_err(THREADS, "joined_after_caught", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
    // Handled tasks are pruned from a long-running school like finished ones.
    assert_eq!(call(THREADS, "guarded", &[2000]), Some(1000));
    // A failure nobody can handle any more still stops a loop that never ends.
    let err = run_err(THREADS, "endless", &[]);
    assert!(err.starts_with("precondition failed at 3:15"), "{err}");
}

#[test]
fn cancel_wakes_a_task_waiting_on_a_channel() {
    assert_eq!(
        run(&wasm(CANCEL), "woken", &[], false).unwrap().1.output,
        ["cancelled"]
    );
}

#[test]
fn cancel_interrupts_sleep() {
    let start = std::time::Instant::now();
    assert_eq!(
        run(&wasm(CANCEL), "woken_from_sleep", &[], false)
            .unwrap()
            .1
            .output,
        ["cancelled"]
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(30));
}

#[test]
fn a_cancelled_task_stops_joining() {
    assert_eq!(
        run(&wasm(CANCEL), "cancelled_joiner", &[], false)
            .unwrap()
            .1
            .output,
        ["join: cancelled"]
    );
}

#[test]
fn cancel_reaches_the_tasks_a_task_spawned() {
    assert_eq!(
        run(&wasm(CANCEL), "grandchildren", &[], false)
            .unwrap()
            .1
            .output,
        ["cancelled"]
    );
}

#[test]
fn a_loop_checks_cancelled() {
    assert_eq!(
        run(&wasm(CANCEL), "checks", &[], false).unwrap().1.output,
        [7]
    );
}

#[test]
fn cancelling_an_ended_task_does_nothing() {
    let out = run(&wasm(CANCEL), "ended", &[], false).unwrap().1.output;
    assert_eq!(out[0], 5);
    assert_eq!(out[1], 5);
    assert_eq!(out[2], "main goes on");
}

#[test]
fn for_loops_end_and_try_join_gives_err_when_cancelled() {
    let out = run(&wasm(CANCEL), "loops_and_tries", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out[0], -1);
    assert_eq!(out[1], "cancelled");
    assert_eq!(out.len(), 2);
}

#[test]
fn cancellation_is_deterministic_under_the_scheduler() {
    let src = r#"
fn waiter(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
fn child(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let t = spawn waiter(ch)
  match t.join() {
    Ok(r) => r,
    Err(why) => Err("child: ${why}"),
  }
}
fn sender(ch: Chan[Int]) -> Result[(), String] with Spawn {
  ch.send(1)?
  Ok(())
}
test "a waiting task is woken" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn waiter(ch)
  t.cancel()
  assert_eq(t.join(), Ok(Err("cancelled")))
}
test "the tasks below are cancelled too" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn child(ch)
  t.cancel()
  let r = t.join().unwrap_or(Ok(0))
  assert(r == Err("cancelled") || r == Err("child: cancelled"))
}
test "an unbuffered send nobody takes gives Err" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn sender(ch)
  t.cancel()
  assert(t.join().unwrap_or(Ok(())).is_err())
}
"#;
    let wasm = common::tests_wasm(src);
    for preemptions in [None, Some(2)] {
        let results = ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                explore: 200,
                preemptions,
                ..Default::default()
            },
        );
        for r in results {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
        }
    }
}

#[test]
fn a_cancelled_arm_is_chosen_in_a_cancelled_select() {
    let out = run(&wasm(CANCEL_STAGE3), "select_arms", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(out, ["cancelled", "cancelled", "got 5", "got 6"]);
}

#[test]
fn a_school_deadline_cancels_its_slow_tasks() {
    let out = run(&wasm(CANCEL_STAGE3), "deadlines", &[], false)
        .unwrap()
        .1
        .output;
    assert_eq!(
        out,
        [
            r#"Ok(Err("cancelled"))"#,
            "Ok(Ok(2))",
            "Ok(7)",
            r#"Ok(Err("cancelled"))"#,
            r#"Ok(Err("cancelled"))"#,
            "at the deadline",
            "Ok(Ok(3))",
        ]
    );
}

#[test]
fn deadlines_and_the_cancelled_arm_are_deterministic_under_the_scheduler() {
    let src = r#"
fn picker(ch: Chan[Int]) -> String with Spawn = select {
  let v = ch.recv() => "got ${v}"
  cancelled() => "cancelled"
}
fn slow() -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(60000))?
  Ok(1)
}
fn fast(n: Int) -> Result[Int, String] with Spawn, Clock {
  sleep(Duration.ms(10))?
  Ok(n)
}
fn stuck(ch: Chan[Int]) -> Result[Int, String] with Spawn {
  let v = ch.recv()?
  Ok(v)
}
test "the cancelled arm" with Spawn {
  let ch: Chan[Int] = chan(0)
  let t = spawn picker(ch)
  t.cancel()
  assert_eq(t.join(), Ok("cancelled"))
}
test "a deadline cancels the slow tasks" with Spawn, Clock {
  let ch: Chan[Int] = chan(0)
  let (a, b, c) = school(deadline: Duration.ms(100)) {
    let a = spawn slow()
    let b = spawn fast(2)
    let c = spawn stuck(ch)
    (a.join(), b.join(), c.join())
  }
  assert_eq(a, Ok(Err("cancelled")))
  assert_eq(b, Ok(Ok(2)))
  assert_eq(c, Ok(Err("cancelled")))
}
test "a deadline cancels a select" with Spawn, Clock {
  let ch: Chan[Int] = chan(0)
  let r = school(deadline: Duration.ms(50)) {
    let t = spawn picker(ch)
    t.join()
  }
  assert_eq(r, Ok("cancelled"))
}
"#;
    let wasm = common::tests_wasm(src);
    let start = std::time::Instant::now();
    for preemptions in [None, Some(2)] {
        let results = ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                explore: 200,
                preemptions,
                ..Default::default()
            },
        );
        for r in results {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
        }
    }
    // Time is virtual: the minute of `slow` is not waited for.
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn clocks_are_virtual_under_ayu_test() {
    let src = r#"
fn napper(origin: Instant, ms: Int) -> Duration with Spawn, Clock {
  let _ = sleep(Duration.ms(ms))
  origin.elapsed()
}
test "with threads" with Spawn, Clock, Stdio {
  let start = Time.now()
  let m = Instant.now()
  let _ = sleep(Duration.ms(250))
  print("${start} ${Time.now().since(start)} ${m.elapsed()}")
  let a = spawn napper(m, 40)
  let b = spawn napper(m, 10)
  print("${a.join()} ${b.join()}")
}
test "without threads" with Clock, Stdio {
  let start = Time.now()
  let m = Instant.now()
  let _ = sleep(Duration.min(1))
  print("${start} ${Time.now().since(start)} ${m.elapsed()}")
}
"#;
    let wasm = common::tests_wasm(src);
    let start = std::time::Instant::now();
    let run = |seed| {
        ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                seed,
                ..Default::default()
            },
        )
        .into_iter()
        .map(|r| {
            assert!(r.failure.is_none(), "{}: {:?}", r.name, r.failure);
            r.output.iter().map(|v| v.to_string()).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
    };
    let first = run(1);
    // 2026-01-01T00:00:00Z, and each clock moves only by the sleeps.
    assert_eq!(
        first,
        [
            vec![
                "2026-01-01T00:00:00Z 250ms 250ms".to_string(),
                "Ok(290ms) Ok(260ms)".to_string(),
            ],
            vec!["2026-01-01T00:00:00Z 1m0s 1m0s".to_string()],
        ]
    );
    for seed in 2..12 {
        assert_eq!(run(seed), first);
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(60));
}

#[test]
fn school_and_select_syntax_errors() {
    assert!(
        compile_err("pub fn f() with Spawn, Clock { school(budget: 5) { () } }")
            .contains("deadline:")
    );
    assert!(
        compile_err("pub fn f() with Spawn { school(deadline: Duration.ms(5)) { () } }")
            .contains("Clock")
    );
    assert!(
        compile_err("fn f(ch: Chan[Int]) -> Int with Spawn = select {\n  let v = ch.recv() => v\n  cancelled() => 1\n  cancelled() => 2\n}")
            .contains("at most one `cancelled()`")
    );
}

#[test]
fn cancel_errors() {
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() with Spawn { let t = spawn f(); h(t) }\nfn h(t: Task[Int]) { t.cancel() }")
            .contains("needs the capability Spawn"),
    );
    assert!(compile_err("pub fn g() -> Bool = cancelled()").contains("Spawn"));
    assert!(compile_err("fn cancelled() -> Bool = true").contains("builtin"));
    assert_eq!(
        compile_err("pub fn g(x: Int) -> Int with Spawn = x.cancel()"),
        "1:39: type Int has no method 'cancel'; it has to_float(), to_float32(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), rotate_right32(n), rotate_left32(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()"
    );
}

#[test]
fn traps_in_tasks_are_failures() {
    let src = "
fn ratio(a: Int, b: Int) -> Int = a / b
fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }
fn said(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"division by zero at 2:37 in 'ratio'\" { -1 } else if m.starts_with(\"the task stopped on a Wasm trap\") { -2 } else { -3 },
}
pub fn divided(b: Int) -> Int with Spawn = said((spawn ratio(7, b)).try_join())
pub fn overflowed() -> Int with Spawn = said((spawn deep(100000000)).try_join())
// A task that ran out of stack does not stop the others.
pub fn others_go_on() -> Int with Spawn {
  let t = spawn deep(100000000)
  let u = spawn deep(1000)
  said(t.try_join()) * 10000 + u.join().unwrap_or(0)
}
pub fn unhandled() -> Int with Spawn {
  let t = spawn deep(100000000)
  1
}
pub fn overflows(a: Int, b: Int) -> Int = a / b
pub fn remainder(a: Int, b: Int) -> Int = a % b
fn plus(a: Int, b: Int) -> Int = a + b
fn told(r: Result[Int, String]) -> Int = match r {
  Ok(v) => v,
  Err(m) => if m == \"integer overflow in `+` at 22:36 in 'plus'\" { -1 } else { -3 },
}
pub fn summed(n: Int) -> Int with Spawn = told((spawn plus(n, 9223372036854775806)).try_join())
";
    assert_eq!(call(src, "divided", &[2]), Some(3));
    assert_eq!(call(src, "divided", &[0]), Some(-1));
    assert_eq!(call(src, "overflowed", &[]), Some(-2));
    assert_eq!(call(src, "others_go_on", &[]), Some(-20000 + 1000));
    let err = run_err(src, "unhandled", &[]);
    assert!(
        err.starts_with("a spawned task failed: runtime error: wasm trap: call stack exhausted"),
        "{err}"
    );
    // MIN / -1 does not fit in an Int: it fails, as an overflowing `+`,
    // `-` or `*` does, and so does MIN % -1.
    assert_eq!(call(src, "overflows", &[i64::MIN, 1]), Some(i64::MIN));
    assert_eq!(
        run_err(src, "overflows", &[i64::MIN, -1]),
        "integer overflow in `/` at 20:45 in 'overflows'"
    );
    assert_eq!(call(src, "remainder", &[i64::MIN, 1]), Some(0));
    assert_eq!(
        run_err(src, "remainder", &[i64::MIN, -1]),
        "integer overflow in `%` at 21:45 in 'remainder'"
    );
    // A task that overflows fails, and `try_join` gives what it says.
    assert_eq!(call(src, "summed", &[1]), Some(i64::MAX));
    assert_eq!(call(src, "summed", &[2]), Some(-1));
}

#[test]
fn threaded_modules_use_wasi_threads() {
    let wasm = wasm_no_trace(THREADS);
    assert_eq!(
        imports(&wasm),
        [
            pair("wasi", "thread-spawn"),
            // Asked once whether the host can wake every thread (SPEC §8.2).
            pair("greent", "wake_all"),
            pair("env", "memory")
        ]
    );
    let exports: Vec<String> = wasmparser::Parser::new(0)
        .parse_all(&wasm)
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::ExportSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_iter().map(|e| e.unwrap().name.to_string()))
        .collect();
    assert!(
        exports.contains(&"wasi_thread_start".to_string()),
        "{exports:?}"
    );
    assert!(exports.contains(&"memory".to_string()), "{exports:?}");
    // Modules without `spawn` keep their own, unshared memory.
    assert!(imports(&wasm_no_trace("pub fn f() -> Int = 1")).is_empty());
}

#[test]
fn spawn_errors() {
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int = (spawn f()).join()").contains("Spawn"),
    );
    assert_eq!(
        compile_err("pub fn g() with Spawn { spawn 1 }"),
        "1:31: `spawn` takes a function call, as in `spawn work(x)`"
    );
    assert!(
        compile_err("pub fn g() with Spawn, Stdio { (spawn print(1)).join() }")
            .contains("'print' is a builtin"),
    );
    // The spawned call needs its own capabilities too.
    assert!(
        compile_err("fn p() with Stdio { print(1) }\npub fn g() with Spawn { (spawn p()).join() }")
            .contains("Stdio"),
    );
    assert_eq!(
        compile_err("pub fn g(x: Int) -> Int = x.join()"),
        "1:28: type Int has no method 'join'; it has to_float(), to_float32(), wrapping_add(b), wrapping_sub(b), wrapping_mul(b), wrapping_neg(), bit_and(b), bit_or(b), bit_xor(b), bit_not(), shift_left(n), shift_right(n), shift_right_unsigned(n), rotate_right32(n), rotate_left32(n), count_ones(), leading_zeros(), trailing_zeros(), abs(), checked_add(b), checked_sub(b), checked_mul(b), to_char() and to_string()"
    );
    assert!(compile_err("fn chan(x: Int) -> Int = x").contains("chan"));
    assert!(
        compile_err("fn f() -> Int = 1\npub fn g() -> Int with Spawn { let t = spawn f(); t.x }")
            .contains("has no fields; did you mean to call a method, as in `.x()`?"),
    );
}

#[test]
fn example_chan() {
    assert_eq!(
        printed(&example("chan")),
        vec![338350, 0, 10, 20, 12, 0, 2, 4]
    );
    assert!(failures(&example("chan")).is_empty());
}

#[test]
fn channels_pass_values_between_threads() {
    for cap in [0, 1, 7] {
        assert_eq!(call(CHANNELS, "fan", &[cap]), Some(2999 * 3000 / 2));
    }
    assert_eq!(call(CHANNELS, "values", &[]), Some(345));
    assert_eq!(
        run_err(CHANNELS, "bad_capacity", &[-1]),
        "precondition failed at 39:11: 'chan' requires 0 <= capacity <= 16777216; the caller passed arguments that break it"
    );
}

#[test]
fn channels_without_spawn_share_memory_only() {
    let src = "pub fn f() -> Int with Spawn { let c = chan(2); let _ = c.send(1); let _ = c.send(2); c.recv().unwrap_or(0) * 10 + c.recv().unwrap_or(0) }";
    assert_eq!(imports(&wasm_no_trace(src)), [pair("env", "memory")]);
    assert_eq!(call(src, "f", &[]), Some(12));
}

#[test]
fn channel_errors() {
    assert!(
        compile_err("pub fn f() -> Int { let c = chan(1); c.send(1); c.recv() }")
            .contains("needs the capability Spawn"),
    );
    assert!(
        compile_err("pub fn f(c: Chan[Int]) -> Int = c.recv()")
            .contains("needs the capability Spawn"),
    );
    assert!(
        compile_err("pub fn f() with Spawn { let c = chan(1); c.push(1) }")
            .contains("has no method 'push'; it has send(value), recv() and close()"),
    );
    assert!(
        compile_err(
            "pub fn f() with Spawn { let c = chan(1); let _ = c.send(1); let _ = c.send(true) }"
        )
        .contains("type mismatch"),
    );
    assert!(
        compile_err("fn f(c: Chan[Int], n: Int) -> Int with Spawn requires c.recv() > n = n")
            .contains("not allowed in contracts"),
    );
}

#[test]
fn exploring_schedules_finds_an_ordering_bug() {
    let r = scheduled("order", 1, 50);
    let seed = r.seed.expect("some schedule runs the second sender first");
    assert!(r.failure.unwrap().contains("left = 21, right = 12"));
    // The seed replays the failure, every time.
    for _ in 0..5 {
        let again = scheduled("order", seed, 1);
        assert_eq!(again.seed, Some(seed));
    }
}

#[test]
fn a_seed_fixes_the_interleaving() {
    let outputs: Vec<Vec<ayu::runtime::Value>> = (0..5)
        .map(|_| scheduled("interleaving", 7, 1).output)
        .collect();
    assert!(outputs.iter().all(|o| *o == outputs[0]), "{outputs:?}");
    let mut sorted: Vec<i64> = outputs[0]
        .iter()
        .map(|v| match v {
            ayu::runtime::Value::Int(n) => *n,
            other => panic!("printed {other:?}"),
        })
        .collect();
    sorted.sort();
    assert_eq!(sorted, (100..110).chain(200..210).collect::<Vec<_>>());
    // Some other seed interleaves differently.
    assert!((8..30).any(|seed| scheduled("interleaving", seed, 1).output != outputs[0]));
}

#[test]
fn deadlocks_are_reported() {
    let r = scheduled("deadlock", 1, 1);
    assert_eq!(
        r.failure.as_deref(),
        Some(
            "deadlock: every task is waiting (main waits to receive from an empty channel in test \"deadlock\"; task 1 waits for a receiver to take its value in send_one)"
        )
    );
}

#[test]
fn systematic_runs_find_the_fewest_preemptions_and_replay_them() {
    // When main waits, which sender runs first is a free choice: no
    // preemption is needed to find the bug.
    let r = systematic("order", 2);
    assert!(r.failure.unwrap().contains("left = 21, right = 12"));
    let key = r.schedule.expect("a failing path");
    assert_eq!(r.complete, None);
    // The path replays the failure.
    let wasm = common::tests_wasm(SCHEDULED);
    let again = ayu::runtime::run_tests_with(
        &wasm,
        "order",
        ayu::runtime::TestOptions {
            schedule: Some(ayu::sched::Path::parse(&key).unwrap()),
            ..Default::default()
        },
    );
    assert_eq!(again[0].schedule.as_deref(), Some(key.as_str()));
    let r = systematic("deadlock", 2);
    assert!(r.failure.unwrap().starts_with("deadlock"));
}

#[test]
fn systematic_runs_say_whether_they_covered_every_schedule() {
    let src = r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }
test "sum" with Spawn {
  let c = chan(2)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  assert_eq(c.recv().unwrap_or(0) + c.recv().unwrap_or(0), 3)
}
"#;
    let wasm = common::tests_wasm(src);
    let run = |preemptions, explore| {
        ayu::runtime::run_tests_with(
            &wasm,
            "",
            ayu::runtime::TestOptions {
                preemptions: Some(preemptions),
                explore,
                ..Default::default()
            },
        )
        .remove(0)
    };
    let all = run(2, 1);
    assert_eq!((all.failure.as_deref(), all.complete), (None, Some(true)));
    assert!(all.schedules > 1);
    // More preemptions, more schedules.
    assert!(run(4, 1).schedules > all.schedules);
    // A limit below that stops early, and says so.
    let some = run(2, 2);
    assert_eq!(some.complete, Some(false));
    assert!(some.to_json().contains(r#""complete":false"#));
}

#[test]
fn normal_builds_do_not_use_the_scheduler() {
    let src = "pub fn f() -> Int with Spawn { let c = chan(1); let _ = c.send(1); c.recv().unwrap_or(0) }";
    assert!(!imports(&wasm(src)).iter().any(|(m, _)| m == "ayu:sched"));
    let test_build = common::tests_wasm(src);
    assert!(imports(&test_build).iter().any(|(m, _)| m == "ayu:sched"));
}

#[test]
fn strings_cross_threads() {
    let src = r#"
fn work(out: Chan[String], id: Int) with Spawn { let _ = out.send("result ${id * 10}") }
pub fn main() with Spawn, Stdio {
  let c = chan(0)
  spawn work(c, 1)
  spawn work(c, 2)
  let a = c.recv().unwrap_or("")
  let b = c.recv().unwrap_or("")
  print(if a == "result 10" { b } else { a })
}
"#;
    for _ in 0..20 {
        assert_eq!(printed(src), ["result 20"]);
    }
}

#[test]
fn closures_in_tasks_and_generic_instances() {
    let src = r#"
fn worker(f: fn(Int) -> Int, out: Chan[Int], x: Int) with Spawn { let _ = out.send(f(x)) }
fn pair[T](a: T, f: fn(T) -> T) -> T = f(f(a))
pub fn main() with Spawn, Stdio {
  let k = 3
  let c = chan(0)
  spawn worker(fn(x) { x * k }, c, 1)
  spawn worker(fn(x) { x * k }, c, 2)
  print(c.recv().unwrap_or(0) + c.recv().unwrap_or(0))
  print(pair(2, fn(x) { x * x }))
  print(pair("a", fn(s) { s + s }))
}
"#;
    for _ in 0..10 {
        let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
        assert_eq!(out, ["9", "16", "aaaa"]);
    }
}

/// Asserts that memory stops growing with the work done: `pages(n)` is the
/// memory (in 64 KB pages) a run of `n` rounds ends with. What tasks keep of
/// the objects they freed grows with the work until their caches are full,
/// up to 64 KB of objects of each size for a task that frees and allocates
/// many, and a few more pages with how many tasks happen to run at once.
/// So after `warm` rounds, `large` rounds may take at most `slack` pages
/// more. A leak keeps growing: `large` is several times `warm`, and even 16
/// bytes a round, the smallest object, takes more than the slack.
fn levels_off(what: &str, pages: impl Fn(i64) -> u64, warm: i64, large: i64, slack: u64) {
    let warmed = pages(warm);
    let grown = pages(large);
    assert!(
        grown <= warmed + slack,
        "{what}: {warmed} pages after {warm} rounds, {grown} after {large}"
    );
    assert!(
        (large - warm) as u64 * 16 > (slack + 1) * 65536,
        "a leak of 16 bytes a round would fit in the slack"
    );
}

#[test]
fn reference_counting_across_threads() {
    // Lists of strings go through a channel while the sender keeps using
    // them, on three threads at once. Counts change atomically, and the
    // free lists are shared under a lock.
    let wasm = wasm(&std::fs::read_to_string("tests/data/rc_threads.ayu").unwrap());
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "stress", &[rounds], false).unwrap();
        assert_eq!(result, Some(240 * rounds));
        host.memory_pages
    };
    // Its caches are still growing after 3,000 rounds (11 to 13 pages, as
    // the threads happen to meet), and level off by 30,000 at 14 to 16: 16
    // after 300,000 too. So the warm-up is 30,000.
    levels_off("lists sent between threads", pages, 30_000, 150_000, 4);
}

#[test]
fn reference_counting_on_explored_schedules() {
    let src = std::fs::read_to_string("tests/data/rc_threads.ayu").unwrap();
    let wasm = common::tests_wasm(&src);
    let r = ayu::runtime::run_tests_with(
        &wasm,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 50,
            ..Default::default()
        },
    );
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].failure, None);
    assert_eq!(r[0].schedules, 50);
}

#[test]
fn reused_memory_is_zeroed_for_new_tasks() {
    // A task allocated in the memory of a freed string of the same size must
    // not see the string's bytes as its state or result.
    let wasm = wasm(&std::fs::read_to_string("tests/data/reuse_task.ayu").unwrap());
    for _ in 0..5 {
        let (result, _) = run(&wasm, "reuse", &[], false).unwrap();
        assert_eq!(result, Some(50 * (44 + 610)));
    }
}

#[test]
fn tasks_and_channels_are_freed() {
    // A finished task is freed once the spawn's value, the school and the
    // thread have all let go of it; it must not be reused before then.
    let src = r#"
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
fn pair(n: Int) -> Int with Spawn {
  let a = spawn fib(n)
  let b = school { spawn fib(n + 1) }
  a.join().unwrap_or(0) + b.join().unwrap_or(0)
}
fn relay(n: Int) -> Int with Spawn {
  let c = chan(1)
  spawn send_twice(c, n)
  (c.recv().unwrap_or("") + c.recv().unwrap_or("")).len()
}
fn send_twice(c: Chan[String], n: Int) with Spawn { let _ = c.send("${n}"); let _ = c.send("ab") }
pub fn many(rounds: Int) -> Int with Spawn {
  var total = 0
  var i = 0
  while i < rounds { total = total + pair(10) + relay(i % 10); i = i + 1 }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "many", &[rounds], false).unwrap();
        assert_eq!(result, Some(rounds * (55 + 89 + 3)));
        host.memory_pages
    };
    // A thread that has ended gives its cache of freed objects back a moment
    // after its task is done, and a task that starts before then takes a new
    // one: how much memory a run uses depends a little on how fast threads
    // end, which a longer run sees more of.
    levels_off("tasks or channels", pages, 20_000, 100_000, 5);
}

/// Tasks that start and end many at a time take their caches of freed
/// objects from one list and leave them there, with no lock: none is lost
/// and none is given to two tasks, so a wave uses the caches (and the
/// memory in them) of those before, and every task's result is its own.
#[test]
fn caches_are_passed_between_tasks_that_start_and_end_together() {
    let src = r#"
fn work(i: Int) -> Int {
  // Allocates and frees in the task's cache.
  var text = ""
  var k = 0
  while k < 20 { text = text + "${i + k}"; k = k + 1 }
  text.len() + i
}
fn wave(n: Int) -> Int with Spawn {
  var tasks: List[Task[Int]] = Nil
  var i = 0
  while i < n { tasks = Cons(spawn work(i), tasks); i = i + 1 }
  var total = 0
  for t in tasks { total = total + t.join().unwrap_or(0 - 1000000) }
  total
}
pub fn waves(rounds: Int) -> Int with Spawn {
  var total = 0
  var i = 0
  while i < rounds { total = total + wave(50); i = i + 1 }
  total
}
"#;
    let one: i64 = (0..50i64)
        .map(|i| {
            (0..20)
                .map(|k| (i + k).to_string().len() as i64)
                .sum::<i64>()
                + i
        })
        .sum();
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "waves", &[rounds], false).unwrap();
        assert_eq!(result, Some(rounds * one));
        host.memory_pages
    };
    // A thread gives its cache back a moment after its task is done, so
    // there are as many caches as threads that were alive at once: at most
    // a few waves' worth, 2 KiB each, however many waves there are. One
    // cache lost in each wave would be 31 pages over the 1,000 waves.
    let (few, many) = (pages(5), pages(1_000));
    assert!(
        many <= few + 10,
        "caches were lost: {few} page(s) for 5 waves, {many} for 1,000"
    );
}

#[test]
fn threads_that_end_after_a_deadlock_do_not_panic() {
    // The deadlock stops the run while two tasks are still there. They end
    // after it, when no thread is left for the scheduler to pick.
    let dir = std::env::temp_dir().join(format!("ayu-deadlock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("t.ayu");
    std::fs::write(
        &file,
        r#"
fn send_one(c: Chan[Int], v: Int) with Spawn { let _ = c.send(v) }

test "deadlock" with Spawn {
  let c: Chan[Int] = chan(0)
  spawn send_one(c, 1)
  spawn send_one(c, 2)
  assert_eq(c.recv(), Ok(1))
  let d: Chan[Int] = chan(0)
  assert_eq(d.recv(), Ok(1))
}
"#,
    )
    .unwrap();
    let (ok, out, err) = ayu_cli(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(out.contains("deadlock: every task is waiting"), "{out}");
    assert!(!err.contains("panicked"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn deadlock_reports_name_failed_tasks() {
    // The task that main waits for failed: the report says so, instead of
    // leaving only "main waits".
    let src = r#"
fn bad(c: Chan[Int]) with Spawn {
  assert(1 == 2)
  let _ = c.send(1)
}
test "waits for a failed task" with Spawn {
  let c = chan(0)
  spawn bad(c)
  assert_eq(c.recv(), Ok(1))
}
"#;
    let wasm = common::tests_wasm(src);
    let r = ayu::runtime::run_tests_with(
        &wasm,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 10,
            ..Default::default()
        },
    )
    .remove(0);
    assert_eq!(
        r.failure.as_deref(),
        Some(
            "deadlock: every task is waiting (main waits to receive from an empty channel in test \"waits for a failed task\"; task 1 failed: assertion failed at 3:3 in 'bad')"
        )
    );
}

// ------------------------------------------------------------------ select

#[test]
fn select_receives_from_whichever_channel_is_ready() {
    let src = std::fs::read_to_string("tests/data/select.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["306", "nothing", "got 7", "6"]);
    // The same under many schedules of the deterministic scheduler.
    let test_build = common::tests_wasm(&src);
    let results = ayu::runtime::run_tests_with(
        &test_build,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 100,
            ..Default::default()
        },
    );
    assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    // Received values are freed.
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 6 + digits(i)).sum()));
        host.memory_pages
    };
    levels_off("received values", pages, 20_000, 60_000, 2);
}

/// What `send` and `recv` give is taken apart without a cell when a `?` or
/// a `match` follows at once, and is a cell when it is kept: the values are
/// the same either way, whatever their type, and they are freed.
#[test]
fn what_a_send_or_a_receive_gives_is_the_same_however_it_is_taken() {
    let src = r#"
fn texts(ch: Chan[String], n: Int) -> Result[(), String] with Spawn {
  var i = 0
  while i < n {
    ch.send("text ${i}")?
    i = i + 1
  }
  Ok(())
}

// The last thing a function does: passed on as it is.
fn next(ch: Chan[String]) -> Result[String, String] with Spawn = ch.recv()

fn lengths(n: Int) -> Result[Int, String] with Spawn {
  let ch: Chan[String] = chan(2)
  let t = spawn texts(ch, n)
  var total = 0
  var i = 0
  while i < n {
    // `?`, a `match`, a kept value, and through a function, in turn.
    if i % 4 == 0 {
      total = total + ch.recv()?.len()
    } else if i % 4 == 1 {
      total = total + match ch.recv() {
        Ok(text) => text.len()
        Err(_) => -1000
      }
    } else if i % 4 == 2 {
      let kept = ch.recv()
      total = total + kept.unwrap_or("").len()
    } else {
      total = total + next(ch)?.len()
    }
    i = i + 1
  }
  t.join()??
  Ok(total)
}

pub fn strings(n: Int) -> Int with Spawn = lengths(n).unwrap_or(-1)

fn halves(ch: Chan[Float], done: Chan[()]) -> Result[(), String] with Spawn {
  ch.send(0.5)?
  ch.send(1.25)?
  done.send(())
}

pub fn floats() -> Int with Spawn {
  let ch: Chan[Float] = chan(0)
  let done: Chan[()] = chan(0)
  spawn halves(ch, done)
  let a = match ch.recv() {
    Ok(x) => x
    Err(_) => -1.0
  }
  let b = ch.recv().unwrap_or(-1.0)
  let ended = match done.recv() {
    Ok(_) => 1
    Err(_) => 0
  }
  ((a + b) * 100.0).to_int() + ended
}
"#;
    let wasm = wasm(src);
    let digits = |i: i64| i.to_string().len() as i64;
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "strings", &[n], false).unwrap();
        assert_eq!(result, Some((0..n).map(|i| 5 + digits(i)).sum()));
        host.memory_pages
    };
    levels_off("what was received", pages, 20_000, 60_000, 2);
    assert_eq!(run(&wasm, "floats", &[], false).unwrap().0, Some(176));
}

/// A send bumps the count a `select` sleeps on only when it finds one
/// counted as asleep, and a `select` looks at its channels again after it
/// counts itself. No wake is lost between the two: selects that keep
/// falling asleep, each fed by two senders on other threads, take every
/// value (a lost wake would leave one asleep, and the run would not end).
#[test]
fn a_select_falling_asleep_misses_no_send() {
    let src = r#"
fn sender(ch: Chan[Int], n: Int) with Spawn {
  var i = 0
  while i < n {
    let _ = ch.send(1)
    i = i + 1
  }
}

fn taker(a: Chan[Int], b: Chan[Int], n: Int) -> Int with Spawn {
  var sum = 0
  var i = 0
  while i < n {
    sum = sum + select {
      let v = a.recv() => v
      let w = b.recv() => w
    }
    i = i + 1
  }
  sum
}

fn pair(n: Int, room: Int) -> Int with Spawn {
  let a = chan(room)
  let b = chan(room)
  spawn sender(a, n)
  spawn sender(b, n)
  taker(a, b, 2 * n)
}

// Unbuffered channels and ones with room, so that both the senders and
// the selects wait.
pub fn race(pairs: Int, n: Int) -> Int with Spawn {
  var tasks: List[Task[Int]] = Nil
  var i = 0
  while i < pairs {
    tasks = Cons(spawn pair(n, i % 3), tasks)
    i = i + 1
  }
  var total = 0
  for t in tasks {
    total = total + t.join().unwrap_or(-1000000)
  }
  total
}
"#;
    let wasm = wasm(src);
    for _ in 0..5 {
        assert_eq!(
            run(&wasm, "race", &[4, 5_000], false).unwrap().0,
            Some(40_000)
        );
    }
}

#[test]
fn select_deadlocks_and_errors() {
    let src = r#"
test "stuck" with Spawn {
  let a: Chan[Int] = chan(0)
  let b: Chan[Int] = chan(0)
  assert_eq(select { let x = a.recv() => x, let y = b.recv() => y }, 1)
}
"#;
    assert_eq!(
        failures(src),
        [(
            "stuck".to_string(),
            "deadlock: every task is waiting (main waits in a select for any of its channels in test \"stuck\")".to_string()
        )]
    );
    let cases = [
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { c.send(1) => 1 }",
            "a select arm waits for a value or the end of a channel",
        ),
        (
            "fn f(c: Chan[Int]) -> Int = select { let v = c.recv() => v }",
            "calling 'select' needs the capability Spawn",
        ),
        (
            "fn f(c: Int) -> Int with Spawn = select { let v = c.recv() => v }",
            "a select arm receives from a channel, found Int",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { let v = c.recv() => v, _ => 1, _ => 2 }",
            "a select has at most one `_` arm",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { let v = c.recv() => v, _ => \"no\" }",
            "branches have different types: Int and String",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

// ------------------------------------------------------------ close and for

#[test]
fn closing_channels() {
    let src = std::fs::read_to_string("tests/data/close.ayu").unwrap();
    let out: Vec<String> = printed(&src).iter().map(|v| v.to_string()).collect();
    assert_eq!(out, ["5050", "30", "ayu koi ", "ayu", "koi"]);
    let test_build = common::tests_wasm(&src);
    let results = ayu::runtime::run_tests_with(
        &test_build,
        "",
        ayu::runtime::TestOptions {
            seed: 1,
            explore: 200,
            ..Default::default()
        },
    );
    assert!(results.iter().all(|r| r.failure.is_none()), "{results:?}");
    // Values received by `for` are freed.
    let wasm = wasm(&src);
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        let digits = |i: i64| i.to_string().len() as i64;
        assert_eq!(result, Some((0..n).map(|i| 6 + digits(i)).sum()));
        host.memory_pages
    };
    levels_off("received values", pages, 20_000, 60_000, 2);
}

#[test]
fn closed_channel_failures_and_errors() {
    let src = r#"
test "send" with Spawn {
  let c = chan(1)
  c.close()
  let _ = c.send(1)
}
test "twice" with Spawn {
  let c: Chan[Int] = chan(1)
  c.close()
  c.close()
}
test "recv" with Spawn {
  let c: Chan[Int] = chan(1)
  c.close()
  assert_eq(c.recv(), Ok(1))
}
"#;
    let got: Vec<String> = failures(src).into_iter().map(|(_, f)| f).collect();
    assert_eq!(
        got,
        [
            "precondition failed at 5:12: 'send' requires the channel is open; the caller passed arguments that break it",
            "precondition failed at 10:4: 'close' requires the channel is open; the caller passed arguments that break it",
            "precondition failed at 15:14: 'recv' requires the channel is open or has values; the caller passed arguments that break it",
        ]
    );
    let cases = [
        (
            "fn f(xs: Int) with Spawn { for x in xs { } }",
            "`for` iterates over a list, an array, a slice, a map, a range (`0..n`) or a channel, found Int",
        ),
        (
            "fn f(c: Chan[Int]) { for x in c { } }",
            "calling 'for' needs the capability Spawn",
        ),
        (
            "fn f(c: Chan[Int]) -> Int with Spawn = select { let v = c.closed() => 1 }",
            "a select arm waits for a value or the end of a channel",
        ),
        (
            "fn f(c: Chan[Int]) with Spawn { c.close(1) }",
            "'close' takes 0 argument(s), but 1 were given",
        ),
    ];
    for (src, want) in cases {
        let err = compile_err(src);
        assert!(err.contains(want), "{src}\n=> {err}");
    }
}

#[test]
fn replays_reproduce_thread_interleavings() {
    let dir = std::env::temp_dir().join(format!("ayu-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("race.ayu");
    std::fs::write(
        &program,
        r#"
fn worker(id: Int, out: Chan[Int], n: Int) with Spawn, Stdio {
  var i = 0
  while i < n {
    let _ = out.send(id * 100 + i)
    if i % 5 == 0 { print("w${id} at ${i}") }
    i = i + 1
  }
}

pub fn main() with Stdio, Spawn {
  let out = chan(1)
  spawn worker(1, out, 20)
  spawn worker(2, out, 20)
  spawn worker(3, out, 20)
  var order = ""
  var i = 0
  while i < 60 {
    order = order + "${out.recv().unwrap_or(0) / 100}"
    i = i + 1
  }
  print(order)
}
"#,
    )
    .unwrap();
    let (program, rec) = (program.to_str().unwrap(), dir.join("race.ayurec"));
    let rec = rec.to_str().unwrap();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..12 {
        let record = format!("--record={rec}");
        let (ok, recorded, err) = ayu_cli(&["run", program, &record]);
        assert!(ok && err.contains("events written"), "{err}");
        let (ok, replayed, err) = ayu_cli(&["replay", rec]);
        assert!(ok && err.contains("the run matched the recording"), "{err}");
        // Every line, in the same order: which worker sent when, and the
        // order the workers' own lines came out in.
        assert_eq!(recorded, replayed);
        seen.insert(recorded);
    }
    // The runs themselves differed: the replays reproduced each one.
    assert!(seen.len() > 1, "all 12 runs interleaved the same way");
    // A recording that does not match what the program does is caught.
    let text = std::fs::read_to_string(rec).unwrap();
    let line = text.lines().find(|l| l.starts_with("O 0.1 ")).unwrap();
    let forged = text.replacen(line, "O 0.1 6e6f7065", 1); // "nope"
    std::fs::write(rec, forged).unwrap();
    let (ok, _, err) = ayu_cli(&["replay", rec]);
    assert!(
        !ok && err.contains("the replay diverged from the recording: thread 0.1 printed"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn arrays_shared_across_threads() {
    // Tasks change their own copies of a shared array of strings while the
    // parent keeps reading it: counts change atomically, and the elements
    // outlive every copy.
    let src = r#"
fn change(a: Array[String], k: Int) -> Int {
  var b = a
  var i = 0
  while i < 50 {
    b = b.set(i % b.len(), "t${k}-${i}").push("x")
    i = i + 1
  }
  b.fold(0, fn(n: Int, s: String) -> Int { n + s.len() })
}

pub fn stress(rounds: Int) -> Int with Spawn {
  var total = 0
  var r = 0
  while r < rounds {
    let a = Array.filled(8, "shared")
    let t1 = spawn change(a, 1)
    let t2 = spawn change(a, 2)
    total = total + a.fold(0, fn(n: Int, s: String) -> Int { n + s.len() })
    total = total + t1.join().unwrap_or(0) + t2.join().unwrap_or(0)
    r = r + 1
  }
  total
}
"#;
    let wasm = wasm(src);
    let pages = |rounds: i64| {
        let (result, host) = run(&wasm, "stress", &[rounds], false).unwrap();
        (result.unwrap(), host.memory_pages)
    };
    let (one, _) = pages(1);
    let (small, _) = pages(5);
    let (large, _) = pages(300);
    assert_eq!((small, large), (5 * one, 300 * one));
    // A task ends a moment after it says it has, so a task that starts then
    // takes a new cache, and each cache keeps up to 32 freed objects of each
    // size: how many caches there are, and how full, goes on growing for
    // thousands of rounds on a machine with other work (once in CI: 1 page
    // after 300 rounds, 4 after 30,000). So the warm-up is 20,000, as for
    // the tests above.
    levels_off("shared arrays", |n| pages(n).1, 20_000, 60_000, 2);
}

/// No channel carries a linear value: one left in the channel, or one whose
/// send fails, would be dropped. A task takes one by `spawn` instead.
#[test]
fn a_channel_cannot_carry_a_linear_value() {
    let head = "linear struct Tx { id: Int }\nimpl Tx { fn commit(self) -> Int = self.id }\nfn work(tx: Tx) -> Int = tx.commit()\n";
    let src = format!(
        "{head}pub fn main() -> Int with Spawn {{\n  let t = spawn work(Tx {{ id: 3 }})\n  match t.join() {{ Ok(n) => n, Err(_) => 0 }}\n}}\n"
    );
    assert_eq!(call(&src, "main", &[]), Some(3));
    for main in [
        "let ch: Chan[Tx] = chan(1)\nlet _ = ch.send(Tx { id: 1 })\n0",
        "let ch: Chan[Option[Tx]] = chan(1)\nlet _ = ch.send(None)\n0",
        "let chs: List[Chan[Tx]] = [].to_list()\nchs.len()",
    ] {
        let e = compile_err(&format!(
            "{head}pub fn main() -> Int with Spawn {{\n{main}\n}}\n"
        ));
        assert!(
            e.contains("a channel cannot carry a linear value: `Chan["),
            "{main}: {e}"
        );
    }
}

#[test]
fn only_functions_that_can_hold_a_task_end_a_school() {
    let src = r#"
fn fib(n: Int) -> Int = if n < 2 { n } else { fib(n - 1) + fib(n - 2) }

// No task can be in these functions' schools.
fn early(n: Int) -> Int {
  if n < 0 {
    return 0
  }
  fib(n)
}
fn checked(n: Int) -> Result[Int, String] = if n > 40 { Err("too large") } else { Ok(fib(n)) }
fn twice(n: Int) -> Result[Int, String] {
  let a = checked(n)?
  Ok(a * 2)
}

// One can be in these: a spawn, a task handed over by a call, a school block.
fn start(n: Int) -> Task[Int] with Spawn = spawn fib(n)
fn handed(n: Int) -> Result[Int, String] with Spawn {
  let t = start(n)
  let u = start(n + 1)
  Ok(t.join()? + u.join()?)
}
fn block(n: Int) -> Result[Int, String] with Spawn {
  let (a, b) = school {
    let a = spawn early(n)
    let b = spawn twice(n)
    (a.join(), b.join())
  }
  Ok(a? + b??)
}
fn unjoined(n: Int) -> Int with Spawn {
  spawn fib(n)
  if n > 8 {
    return 1
  }
  n
}

pub fn main() -> Int with Spawn {
  let h = match handed(10) { Ok(v) => v, Err(_) => -1 }
  let b = match block(10) { Ok(v) => v, Err(_) => -1 }
  // (`unjoined` is given what takes each of its ways out.)
  h * 1000000 + b * 1000 + unjoined(7) + unjoined(9) + early(-1)
}
"#;
    let wasm = wasm_no_trace(src);
    // fib(10) + fib(11) = 144; fib(10) + 2 * fib(10) = 165; 7 + 1 = 8.
    assert_eq!(run(&wasm, "main", &[], false).unwrap().0, Some(144_165_008));
    let mut imports = 0;
    let mut names = Vec::new();
    let mut bodies = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.unwrap() {
            wasmparser::Payload::ImportSection(r) => {
                imports = r
                    .into_imports()
                    .filter(|i| matches!(i.as_ref().unwrap().ty, wasmparser::TypeRef::Func(_)))
                    .count() as u32;
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                let mut called = Vec::new();
                for op in body.get_operators_reader().unwrap() {
                    if let wasmparser::Operator::Call { function_index } = op.unwrap() {
                        called.push(function_index);
                    }
                }
                bodies.push(called);
            }
            wasmparser::Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(reader) = c.as_known() {
                    for part in reader {
                        if let wasmparser::Name::Function(map) = part.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                names.push((n.index, n.name.to_string()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let index = |name: &str| names.iter().find(|(_, n)| n == name).map(|(i, _)| *i);
    let end = index("ayu.school_end").expect("ayu.school_end");
    // (A function nothing calls is not in the module, and ends nothing.)
    let ends = |name: &str| match index(name) {
        Some(i) => bodies[(i - imports) as usize]
            .iter()
            .filter(|c| **c == end)
            .count(),
        None => 0,
    };
    for name in ["fib", "early", "checked", "twice", "main"] {
        assert_eq!(ends(name), 0, "{name}");
    }
    for name in ["start", "handed", "block", "unjoined"] {
        assert!(ends(name) > 0, "{name}");
    }
    // `unjoined` ends its school at its `return` and at its end.
    assert_eq!(ends("unjoined"), 2);
}

#[test]
fn tasks_keep_freed_objects_and_pass_them_on_in_batches() {
    // A task allocates from and frees to its own cache, and only full
    // batches go through the shared lists. Whatever the direction (task to
    // task, task to the calling thread and back, tasks that end and leave
    // their caches), what one thread frees another must be able to take, or
    // memory would grow with the work done.
    let wasm = wasm(&std::fs::read_to_string("tests/data/thread_cache.ayu").unwrap());
    // "t-i": three letters for i < 10, four for 10 <= i < 100.
    let list = |n: i64| 3 * n.min(10) + 4 * (n - 10).max(0);
    for (func, warm, expected) in [
        (
            "one_way",
            20_000,
            &(|n: i64| n * list(40)) as &dyn Fn(i64) -> i64,
        ),
        ("with_main", 20_000, &|n: i64| n * (list(40) + list(7))),
        ("many", 6_000, &|n: i64| n * list(20)),
    ] {
        let pages = |n: i64| {
            let (result, host) = run(&wasm, func, &[n], false).unwrap();
            assert_eq!(result, Some(expected(n)), "{func}({n})");
            host.memory_pages
        };
        levels_off(func, pages, warm, 4 * warm, 2);
    }
}

#[test]
fn a_thread_that_sleeps_on_a_channel_is_woken() {
    // A send, a receive and a close wake only the threads counted as
    // sleeping. Every kind of sleeper is here (a receiver, an unbuffered
    // sender, a sender waiting for room, a select), many times over: one
    // that was not counted would not get its value.
    let wasm = wasm(&std::fs::read_to_string("tests/data/chan_sleepers.ayu").unwrap());
    for n in [1, 50, 3000] {
        let expected = n + (0..n).sum::<i64>() + (0..n).map(|i| 1_000_000 + i).sum::<i64>();
        for _ in 0..3 {
            let (result, _) = run(&wasm, "every_way", &[n], false).unwrap();
            assert_eq!(result, Some(expected), "every_way({n})");
        }
    }
}

#[test]
fn a_school_throws_a_failure_at_the_same_spawn_as_when_it_walked_its_list_each_time() {
    // A school walks its list of tasks only when it has to. Each function
    // gives the steps it reached (1, 2, 4) plus 1000 for having failed, with
    // 0, a few and more than sixteen live tasks in the list.
    let wasm = wasm(&std::fs::read_to_string("tests/data/school_walks.ayu").unwrap());
    for n in [0, 5, 40] {
        for (func, steps) in [
            // Thrown at the spawn after the failure.
            ("among_live", 1001),
            // Held by code: left for the end of the school.
            ("held_then_dropped", 1007),
            ("handed_a_failed_task", 1007),
        ] {
            let (result, _) = run(&wasm, func, &[n], false).unwrap();
            assert_eq!(result, Some(steps), "{func}({n})");
        }
    }
    // Tasks that have ended are still freed as the school goes on.
    let pages = |n: i64| {
        let (result, host) = run(&wasm, "churn", &[n], false).unwrap();
        assert_eq!(result, Some(n));
        host.memory_pages
    };
    let (few, many) = (pages(200), pages(3000));
    assert!(
        many <= few + 2,
        "{few} pages for 200 tasks, {many} for 3000"
    );
}

/// `ayu run` runs a module with threads on greent (SPEC §8.4): its output is
/// the same as on OS threads (`AYU_RUNTIME=threads`), and a task waiting in
/// `sleep` parks only its green thread, so five of them on one worker
/// (`AYU_WORKERS=1`) take the time of one.
#[test]
fn greent_runs_threaded_programs() {
    let dir = std::env::temp_dir().join(format!("ayu-greent-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |file: &std::path::Path, env: &[(&str, &str)]| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
        cmd.args(["run", file.to_str().unwrap()]);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let out = cmd.output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    for example in ["examples/spawn.ayu", "examples/chan.ayu"] {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(example);
        let greent = run(&file, &[]);
        let threads = run(&file, &[("AYU_RUNTIME", "threads")]);
        assert!(greent.0, "{example}: {}", greent.2);
        assert_eq!(greent.1, threads.1, "{example}");
    }
    // A program that turns its tracing off and on runs there too, untraced.
    let toggles = dir.join("toggles.ayu");
    std::fs::write(
        &toggles,
        "fn off() with Log = set_tracing(false)\n\
         pub fn main() with Log, Spawn, Stdio {\n  let _ = (spawn off()).join()\n  set_tracing(true)\n  \
         let _ = set_trace_sampling(ratio: 0.5)\n  let t = tracing()\n  print(\"${t.on} ${t.ratio} ${t.exporting}\")\n}\n",
    )
    .unwrap();
    let greent = run(&toggles, &[]);
    assert!(greent.0, "{}", greent.2);
    assert_eq!(greent.1, run(&toggles, &[("AYU_RUNTIME", "threads")]).1);
    let sleepy = dir.join("sleepy.ayu");
    std::fs::write(
        &sleepy,
        "fn nap(i: Int) -> Int with Clock {\n  let _ = sleep(Duration.ms(300))\n  i\n}\n\
         pub fn main() with Stdio, Clock, Spawn {\n  let started = Instant.now()\n  let a = spawn nap(1)\n  let b = spawn nap(2)\n  let c = spawn nap(3)\n  let d = spawn nap(4)\n  let e = spawn nap(5)\n  \
         let sum = match (a.join(), b.join(), c.join(), d.join(), e.join()) {\n    (Ok(a), Ok(b), Ok(c), Ok(d), Ok(e)) => a + b + c + d + e\n    _ => 0\n  }\n  \
         print(\"${sum} ${started.elapsed().as_ms()}\")\n}\n",
    )
    .unwrap();
    // The program times its own naps, so the time it takes to compile does
    // not count: one after another they would take 1500 ms.
    let (ok, out, err) = run(&sleepy, &[("AYU_WORKERS", "1")]);
    let took = out
        .strip_prefix("15 ")
        .and_then(|ms| ms.trim_end().parse::<u64>().ok());
    assert!(ok && took.is_some_and(|ms| ms < 1200), "{out}{err}");
    let (ok, _, err) = run(&sleepy, &[("AYU_WORKERS", "none")]);
    assert!(!ok && err.contains("AYU_WORKERS"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// On greent a wait of the module has no timeout (SPEC §8.2), so a
/// cancellation wakes every task it stops: the task, and those below it,
/// in a `join`, a `recv`, a `send` and a `select`, whether they wait already
/// or are about to. One that was not woken would wait for ever. On OS
/// threads the same program ends by its waits' timeouts.
#[test]
fn a_cancellation_wakes_the_tasks_below_the_cancelled_one() {
    let dir = std::env::temp_dir().join(format!("ayu-cancel-wakes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("cancel_wakes.ayu");
    let source = std::fs::read_to_string("tests/data/cancel_wakes.ayu").unwrap();
    std::fs::write(
        &file,
        format!(
            "{source}\npub fn main() with Stdio, Spawn, Clock {{ print(cancelled_families(60)) }}\n"
        ),
    )
    .unwrap();
    for (runtime, workers) in [("greent", "1"), ("greent", "4"), ("threads", "4")] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", file.to_str().unwrap()])
            .env("AYU_RUNTIME", runtime)
            .env("AYU_WORKERS", workers)
            .output()
            .unwrap();
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            out.status.success() && stdout == "60\n",
            "{runtime}, {workers} worker(s): {stdout}{stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A failure on greent is reported as on OS threads (SPEC §8.4): the site
/// of a failed check in `main`, a task that stopped on a trap, which its
/// `try_join` sees as `Err` while the run goes on, and a school that finds
/// such a task when it spawns the next one.
#[test]
fn greent_reports_failures_as_threads_does() {
    let dir = std::env::temp_dir().join(format!("ayu-greent-fail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |file: &std::path::Path, runtime: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
            .args(["run", file.to_str().unwrap()])
            .env("AYU_RUNTIME", runtime)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let deep = "fn deep(n: Int) -> Int = if n == 0 { 0 } else { 1 + deep(n - 1) }\n\
                fn ratio(a: Int, b: Int) -> Int = a / b\n\
                fn nap(ms: Int) -> Int with Clock {\n  let _ = sleep(Duration.ms(ms))\n  ms\n}\n";
    let programs = [
        (
            "assert",
            "pub fn main() with Spawn {\n  let t = spawn ratio(7, 2)\n  assert_eq(t.join().unwrap_or(0), 4)\n}\n",
            "assertion failed at 9:3 in 'main': left = 3, right = 4",
        ),
        (
            "try_join",
            "pub fn main() with Stdio, Spawn {\n  let t = spawn deep(100000000)\n  let u = spawn ratio(7, 0)\n  let v = spawn ratio(7, 2)\n  \
             match t.try_join() {\n    Ok(_) => print(\"no\")\n    Err(m) => print(if m.starts_with(\"the task stopped on a Wasm trap\") { \"a trap\" } else { m })\n  }\n  \
             match u.try_join() {\n    Ok(_) => print(\"no\")\n    Err(m) => print(m)\n  }\n  print(v.join().unwrap_or(0))\n}\n",
            "",
        ),
        (
            "join",
            "pub fn main() -> Int with Spawn {\n  let t = spawn deep(100000000)\n  t.join().unwrap_or(0)\n}\n",
            "a spawned task failed: runtime error: wasm trap: call stack exhausted",
        ),
        // The sleep is for the task to have stopped: the trap is reported
        // with the stack's frames, which takes a while in a debug build on
        // a busy machine (300 ms was too short once on CI).
        (
            "school",
            "pub fn main() with Stdio, Spawn, Clock {\n  spawn deep(100000000)\n  let _ = sleep(Duration.ms(2000))\n  spawn nap(1)\n  print(\"not reached\")\n}\n",
            "a spawned task failed: runtime error: wasm trap: call stack exhausted",
        ),
    ];
    for (name, main, failure) in programs {
        let file = dir.join(format!("{name}.ayu"));
        std::fs::write(&file, format!("{deep}{main}")).unwrap();
        let greent = run(&file, "greent");
        let threads = run(&file, "threads");
        // How deep a stack overflow goes (`deep x8178`) depends on each
        // runtime's stack size, so the count of repeated frames is left out.
        let masked = |r: &(bool, String, String)| (r.0, r.1.clone(), mask_repeats(&r.2));
        assert_eq!(masked(&greent), masked(&threads), "{name}");
        assert_eq!(greent.0, failure.is_empty(), "{name}: {greent:?}");
        assert!(greent.2.contains(failure), "{name}: {greent:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_task_that_uses_up_its_chunk_gives_back_nothing_else() {
    // A task that ends gives the rest of its chunk of new memory to the list
    // of large objects. Its size was taken as `end - chunk - header` and
    // compared unsigned, so a chunk used up to the byte gave a size that
    // wrapped around, and the memory after the chunk, which another object
    // held, went to the list: a later large object overwrote that one (an
    // `unaligned atomic` trap, or a node that changed), and a list of large
    // objects that came round to itself hung the allocator under its lock
    // (bench/server stopped in 4 runs of 10). Nodes are 64 bytes with their
    // header, which divides each chunk, and each count from 90 to 520 is
    // tried, so some task ends with its chunk used up. Without the fix, one
    // run in three failed; this runs it ten times.
    let src = r#"
struct Node {
  a: Int
  b: Int
  c: Int
  d: Int
  e: Int
  f: Int
  g: Int
}

// Makes `n` nodes of 64 bytes each from the task's chunks of new memory, so
// that some task ends with its chunk used up to the byte; keeps them while
// it makes large arrays, then checks they are as made.
fn work(n: Int) -> Int {
  var nodes: Array[Node] = Array.with_capacity(600)
  var i = 0
  while i < n {
    nodes = nodes.push(Node { a: i, b: i + 1, c: i + 2, d: i + 3, e: i + 4, f: i + 5, g: i + 6 })
    i = i + 1
  }
  let big: Array[Int] = Array.filled(300 + n, n)
  var bad = 0
  for x in nodes {
    if x.b != x.a + 1 || x.g != x.a + 6 {
      bad = bad + 1
    }
  }
  bad + big.at(0) - n
}

pub fn main() with Spawn, Stdio {
  var bad = 0
  var round = 0
  while round < 60 {
    var tasks: Array[Task[Int]] = []
    var n = 90
    while n < 520 {
      tasks = tasks.push(spawn work(n))
      n = n + 1
    }
    for t in tasks {
      bad = bad + match t.join() {
        Ok(b) => b
        Err(_) => 1000
      }
    }
    round = round + 1
  }
  print(bad)
}
"#;
    for _ in 0..10 {
        let out: Vec<String> = printed(src).iter().map(|v| v.to_string()).collect();
        assert_eq!(out, ["0"]);
    }
}

/// A task that waits on a clock or the network first gives back what its
/// cache kept for being busy (up to 64 KB of each size), so that memory goes
/// with the tasks that run, not with those that wait: a server's connections
/// spend most of their time waiting for the next request (`bench/server`'s
/// most memory went from 91 MB to 28 MB). How much memory a run ends with
/// depends on how many tasks the machine runs at once, so this checks the
/// code instead: each call of `sleep` comes right after `ayu.give_back`, and
/// a program without tasks has neither the helper nor the call.
#[test]
fn waiting_tasks_give_back_what_they_kept() {
    use wasmparser::{Name, NameSectionReader, Operator, Parser, Payload, TypeRef};
    let calls_before_sleep = |w: &[u8]| -> (Vec<Option<u32>>, Option<u32>) {
        let (mut sleep, mut give_back, mut funcs) = (None, None, 0u32);
        let mut before = Vec::new();
        for payload in Parser::new(0).parse_all(w) {
            match payload.unwrap() {
                Payload::ImportSection(r) => {
                    for i in r.into_imports() {
                        let i = i.unwrap();
                        if let TypeRef::Func(_) = i.ty {
                            if i.name == "sleep" {
                                sleep = Some(funcs);
                            }
                            funcs += 1;
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    let mut last = None;
                    for op in body.get_operators_reader().unwrap() {
                        match op.unwrap() {
                            Operator::Call { function_index } => {
                                if Some(function_index) == sleep {
                                    before.push(last);
                                }
                                last = Some(function_index);
                            }
                            _ => last = None,
                        }
                    }
                }
                Payload::CustomSection(c) if c.name() == "name" => {
                    let r = NameSectionReader::new(wasmparser::BinaryReader::new(
                        c.data(),
                        c.data_offset(),
                    ));
                    for n in r {
                        if let Name::Function(map) = n.unwrap() {
                            for naming in map {
                                let naming = naming.unwrap();
                                if naming.name == "ayu.give_back" {
                                    give_back = Some(naming.index);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        (before, give_back)
    };
    let tasks = r#"
fn nap(ms: Int) -> Int with Clock {
  let _ = sleep(Duration.ms(ms))
  ms
}
pub fn main() with Spawn, Clock, Stdio {
  let t = spawn nap(1)
  print(nap(2) + t.join().unwrap_or(0))
}
"#;
    let (before, give_back) = calls_before_sleep(&wasm(tasks));
    assert!(give_back.is_some(), "no ayu.give_back");
    assert!(!before.is_empty(), "no call of sleep");
    assert!(
        before.iter().all(|b| *b == give_back),
        "{before:?}, ayu.give_back is {give_back:?}"
    );
    let alone = calls_before_sleep(&wasm(&tasks.replace("Spawn, ", "").replace(
        "  let t = spawn nap(1)\n  print(nap(2) + t.join().unwrap_or(0))",
        "  print(nap(2))",
    )));
    assert_eq!(alone.1, None, "ayu.give_back in a program without tasks");
    assert!(
        !alone.0.is_empty(),
        "no call of sleep in a program without tasks"
    );
}
