// The type definitions of a JavaScript library, `vendor/x.d.ts` beside
// `vendor/x.js` (SPEC §10.4): what a program does with the library is checked
// against them before it runs, and what is not understood of them is not.
mod common;
use common::*;

/// Definitions in the ways libraries write them.
const TYPES: &str = include_str!("data/js/types/plot.d.ts");
const SERIES: &str = include_str!("data/js/types/series.d.ts");
const APP: &str = include_str!("data/js/types/app.ayu");

fn project(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-dts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vendor")).unwrap();
    std::fs::write(dir.join("ayu.toml"), "[package]\nayu = \"0.1\"\n").unwrap();
    std::fs::write(dir.join("vendor/plot.js"), "export class Plot {}\n").unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

const ALL: [(&str, &str); 3] = [
    ("app.ayu", APP),
    ("vendor/plot.d.ts", TYPES),
    ("vendor/series.d.ts", SERIES),
];

/// `ayu check` of the app in `dir`: whether it is right, and what is said.
fn check(dir: &std::path::Path) -> (bool, String) {
    let (ok, out, err) = ayu_cli(&["check", dir.join("app.ayu").to_str().unwrap()]);
    (ok, out + &err)
}

/// `APP` with `from`, which it has once, as `to`.
fn changed(from: &str, to: &str) -> String {
    assert_eq!(APP.matches(from).count(), 1, "{from}");
    APP.replace(from, to)
}

/// An option of another name is passed over by a library, which draws
/// something else and says nothing.
#[test]
fn a_mistake_is_an_error_at_its_place() {
    let cases = [
        (
            "plot.Plot.new(canvas, options)",
            "plot.Plto.new(canvas, options)",
            ":32:17: the module has no `Plto`; did you mean `Plot`?",
        ),
        (
            "self, canvas: js.Value) -> plot.Plot",
            "self, canvas: js.Value) -> plot.Plto",
            "plot.d.ts has no type `Plto`; did you mean `Plot`?",
        ),
        (
            "animate: false",
            "animat: false",
            "`options.look` has no `animat`; did you mean `animate`?",
        ),
        (
            "animate: false",
            "animate: \"no\"",
            "`options.look.animate` is boolean, not \"no\"",
        ),
        (
            "kind: \"bar\"",
            "kind: \"bra\"",
            "`options.kind` is \"bar\" | \"line\" | \"pie\", not \"bra\"; did you mean `bar`?",
        ),
        (
            "label: \"a\"",
            "lable: \"a\"",
            "`options.series[0]` has no `lable`; did you mean `label`?",
        ),
        (
            "p.resize(1, 2)",
            "p.resize(1, \"2\")",
            "`height` is number, not \"2\"",
        ),
        (
            "p.resize(1, 2)",
            "p.resize(1)",
            "`resize` takes 2 arguments, not 1",
        ),
        (
            "p.resize(1, 2)",
            "p.resiez(1, 2)",
            "Plot has no `resiez`; did you mean `resize`?",
        ),
        // Through a field, a function of the program, a closure and a call's result.
        ("h.plot.update()", "h.plot.updaet()", "Plot has no `updaet`"),
        ("again.update()", "again.updaet()", "Plot has no `updaet`"),
        ("inner.update()", "inner.updaet()", "Plot has no `updaet`"),
        (".draw(\"now\")", ".darw(\"now\")", "Plot has no `darw`"),
        // What a callback is given, whose type is written.
        (
            "event.point.x",
            "event.piont.x",
            "PressEvent has no `piont`; did you mean `point`?",
        ),
        // Of a kind of its own: `hole` is of a pie.
        (
            "hole: \"50%\"",
            "stacked: true",
            "`options.look` has no `stacked`",
        ),
        // A method that is inherited, and one that is hidden.
        ("p.remove()", "p.removed()", "Plot has no `removed`"),
        ("p.remove()", "p.secret()", "Plot has no `secret`"),
    ];
    let dir = project("wrong", &ALL);
    for (from, to, says) in cases {
        std::fs::write(dir.join("app.ayu"), changed(from, to)).unwrap();
        let (ok, said) = check(&dir);
        assert!(!ok && said.contains(says), "{to}: wanted {says:?}:\n{said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error where nothing is wrong, for which such a check is turned off.
#[test]
fn a_right_program_is_right_and_told_what_was_not_checked() {
    let dir = project("right", &ALL);
    let (ok, said) = check(&dir);
    assert!(ok, "{said}");
    let line = |text: &str| APP.lines().position(|l| l.contains(text)).unwrap() + 1;
    assert_eq!(
        said.lines()
            .next()
            .unwrap()
            .split_once("app.ayu: ")
            .unwrap()
            .1,
        format!(
            "14 of 15 use(s) of JavaScript checked against its type definitions; not checked: line(s) {}",
            line("loose.anything(1)")
        )
    );
    // The page does not have the definitions, and is as without them.
    let out = dir.join("web");
    let (app, to) = (dir.join("app.ayu"), out.to_str().unwrap().to_string());
    let args = ["build", app.to_str().unwrap(), "--target", "web", "-o", &to];
    let (ok, _, err) = ayu_cli(&args);
    assert!(ok, "{err}");
    assert!(out.join("vendor/plot.js").is_file());
    assert!(!out.join("vendor/plot.d.ts").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Definitions that are wrong or older than the library, which leave no way
/// to call what is there.
#[test]
fn what_is_written_to_be_a_value_is_not_checked() {
    let dir = project("loose", &ALL);
    for (from, to) in [
        ("let again = make", "let again: js.Value = make"),
        ("let options = js.of", "let options: js.Value = js.of"),
    ] {
        let src = changed(from, to)
            .replace("again.update()", "again.newerThanThat()")
            .replace("animate: false", "newerThanThat: false");
        std::fs::write(dir.join("app.ayu"), &src).unwrap();
        let (ok, said) = check(&dir);
        // Only the other of the two is still wrong.
        let other = if to.contains("again") {
            "`options.look` has no"
        } else {
            "Plot has no"
        };
        assert!(!ok && said.contains(other), "{to}:\n{said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_definitions_nothing_is_checked_and_that_is_said() {
    let dir = project(
        "none",
        &[("app.ayu", &changed("p.resize(1, 2)", "p.resiez(1, 2)"))],
    );
    let (ok, said) = check(&dir);
    assert!(
        ok && said.contains(
            "JavaScript not checked: no type definitions beside vendor/plot.js (vendor/plot.d.ts)"
        ),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tool that stops at syntax newer than it knows: here that is passed over,
/// and what may be in it is not an error.
#[test]
fn what_is_not_understood_is_never_an_error() {
    let odd = [
        "export satisfies ~~ %% strange {{ } nested }\n",
        "export type Odd = <<<>>> 5 +;\n",
        "export * from \"./not-there.js\";\n",
        "export * from \"some-package\";\n",
    ];
    let app = changed(
        "plot.Plot.new(canvas, options)",
        "plot.Unheard.new(canvas, options)",
    );
    for add in odd {
        let types = format!("{add}{TYPES}");
        let mut files = ALL;
        files[1].1 = &types;
        let dir = project("odd", &files);
        let (ok, said) = check(&dir);
        assert!(ok, "{add}\n{said}");
        std::fs::write(dir.join("app.ayu"), &app).unwrap();
        let (ok, said) = check(&dir);
        assert!(ok, "{add}\n{said}");
        if add.contains("export satisfies") {
            assert!(said.contains("not read: vendor/plot.d.ts:1"), "{said}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Types that go round, which a naive reader follows for ever.
#[test]
fn definitions_that_go_round_come_to_an_end() {
    let round = [
        "export type A = A;\nexport class Plot extends Plot { a: A }\n",
        "export type T<X> = T<T<X>>;\nexport const Plot: T<string>;\n",
        "export * from \"./plot.js\";\nexport { Plot } from \"./plot.js\";\n",
        "type D<X> = X extends D<X> ? D<D<X>> : D<[X]>;\nexport const Plot: D<string>;\n",
        "export type R = { [K in keyof R]: R[K] };\nexport const Plot: R;\n",
    ];
    for types in round {
        let mut files = ALL;
        files[1].1 = types;
        let dir = project("round", &files);
        let start = std::time::Instant::now();
        // (Whether it finds the program right does not matter here.)
        let (_, said) = check(&dir);
        assert!(said.contains("app.ayu"), "{types}\n{said}");
        assert!(!said.contains("panicked"), "{types}\n{said}");
        assert!(start.elapsed().as_secs() < 20, "{types}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

const THROUGH: &str = include_str!("data/js/types/through.ayu");

/// A check that follows a value only through variables says nothing of the
/// markers of a map, which are in an array.
#[test]
fn a_value_is_followed_through_the_program_s_own_types() {
    let mut files = ALL;
    files[0].1 = THROUGH;
    let dir = project("through", &files);
    let (ok, said) = check(&dir);
    assert!(ok, "{said}");
    let line = |text: &str| THROUGH.lines().position(|l| l.contains(text)).unwrap() + 1;
    let not = format!(
        "; not checked: line(s) {}, {}\n",
        line("x.anything(1)"),
        line("x.anything(2)")
    );
    assert!(said.contains(&not), "wanted {not}:\n{said}");
    // Each use, by what it is called with, as a mistake.
    let moves = (1..=27).map(|n| format!("move({n}"));
    let more = ["draw(6", "draw(7", "draw(21", "resize(1, 2"].map(String::from);
    let uses: Vec<String> = moves
        .filter(|u| THROUGH.contains(u.as_str()))
        .chain(more)
        .collect();
    assert_eq!(uses.len(), 19, "{uses:?}");
    // (In a few programs, whose mistakes are told one at a time.)
    std::thread::scope(|s| {
        for (part, uses) in uses.chunks(10).enumerate() {
            let (dir, files) = (project(&format!("through-{part}"), &files), &files);
            s.spawn(move || {
                for u in uses {
                    let (name, _) = u.split_once('(').unwrap();
                    let wrong = u.replacen(name, &format!("{name}d"), 1);
                    let at = THROUGH.lines().position(|l| l.contains(u.as_str()));
                    std::fs::write(dir.join("app.ayu"), files[0].1.replacen(u, &wrong, 1)).unwrap();
                    let (ok, said) = check(&dir);
                    let says = format!("has no `{name}d`; did you mean `{name}`?");
                    let place = format!("app.ayu:{}:", at.unwrap() + 1);
                    assert!(
                        !ok && said.contains(&says) && said.contains(&place),
                        "{u}, {place}:\n{said}"
                    );
                }
                let _ = std::fs::remove_dir_all(&dir);
            });
        }
    });
    for (from, to, says) in [
        (
            "one.resize",
            "one.reesize",
            "Mark | Plot has no `reesize`; did you mean `resize`?",
        ),
        (
            "last = plot.Mark.new(x)",
            "last = last.moev(x)",
            "Mark has no `moev`",
        ),
    ] {
        assert_eq!(THROUGH.matches(from).count(), 1, "{from}");
        std::fs::write(dir.join("app.ayu"), THROUGH.replace(from, to)).unwrap();
        let (ok, said) = check(&dir);
        assert!(!ok && said.contains(says), "{to}: wanted {says:?}:\n{said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Bodies gone over until nothing changes, one in another: a checker that
/// does so without a limit takes twice as long for each one more.
#[test]
fn closures_in_closures_do_not_take_for_ever() {
    let mut body = "m = whole; m.draw(1)".to_string();
    for n in 0..14 {
        body = format!(
            "[1].fold(plot.Mark.new({n}), fn(a, x) {{ var m = a; for y in [x] {{ m.move(y); {body} }}; m }})"
        );
    }
    let from = "    let make = fn(x: Int)";
    assert_eq!(THROUGH.matches(from).count(), 1);
    let app = THROUGH.replace(from, &format!("    {body}\n{from}"));
    let mut files = ALL;
    files[0].1 = &app;
    let dir = project("deep", &files);
    let start = std::time::Instant::now();
    let (_, said) = check(&dir);
    assert!(start.elapsed().as_secs() < 30, "{said}");
    assert!(!said.contains("type mismatch"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
