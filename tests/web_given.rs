// What a part deep in a page is given without the parts between naming it
// (SPEC §10.4): `given lang: Lang` in its `view`, `<ayu:give lang=${...}>`
// around.
mod common;
use common::*;

const ORDERS: &str = include_str!("data/given_orders.ayu");

fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ayu-given-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The page `main` of `dir` built with `flags`, at the start and after each
/// of `clicks`, the n-th button of the page.
fn pages(dir: &std::path::Path, flags: &[&str], clicks: &[u32]) -> Vec<String> {
    let out = dir.join(format!("web{}", flags.join("")));
    let main = dir.join("main.ayu");
    let mut args = vec!["build", main.to_str().unwrap(), "--target", "web", "-o"];
    args.push(out.to_str().unwrap());
    args.extend(flags);
    let made = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .args(&args)
        .env("AYU_HOME", std::env::temp_dir().join("ayu-selfhost-home"))
        .env("AYU_NO_CACHE", "1")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success(), "{flags:?}: {err}");
    let drive = r#"
import { readFileSync } from "node:fs";
import { start } from "./ayu.js";
const app = await start(readFileSync(new URL("./main.wasm", import.meta.url)), null);
console.log(app.html());
for (const c of process.argv.slice(2)) {
  app.dispatch(Number(c));
  await new Promise((r) => setTimeout(r, 5));
  console.log(app.html());
}
process.exit(0);
"#;
    std::fs::write(out.join("drive.mjs"), drive).unwrap();
    let run = std::process::Command::new("node")
        .arg(out.join("drive.mjs"))
        .args(clicks.iter().map(u32::to_string))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{flags:?}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let pages = String::from_utf8(run.stdout).unwrap();
    pages.lines().map(str::to_string).collect()
}

fn no_node() -> bool {
    let none = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err();
    if none {
        eprintln!("node is not installed: not running the web app");
    }
    none
}

/// The amounts and the message a page shows.
fn seen(page: &str) -> Vec<String> {
    page.split('<')
        .filter_map(|p| p.split_once('>'))
        .map(|(_, text)| text.to_string())
        .filter(|t| !t.is_empty() && !t.starts_with('#') && t != "English")
        .collect()
}

/// The value reaches the deep part, follows a change, and what the deep part
/// tells reaches the page that gives the function.
#[test]
fn a_deep_part_is_given_what_the_page_gives() {
    if no_node() {
        return;
    }
    let dir = dir("orders");
    std::fs::write(dir.join("main.ayu"), ORDERS).unwrap();
    for flags in [&[][..], &["--vdom"][..], &["--selfhost"][..]] {
        let pages = pages(&dir, flags, &[1, 0, 2, 3]);
        let shown: Vec<Vec<String>> = pages.iter().map(|p| seen(p)).collect();
        assert_eq!(
            shown,
            [
                &[][..],
                &["1200円"],
                &["JPY 1200"],
                &["JPY 1200", "total 1200"],
                &["JPY 1200", "JPY 800", "total 1200"],
            ],
            "{flags:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// In a part that holds one of its own type, in what is put between a part's
/// tags, in a package's part, and by the innermost of two `<ayu:give>`.
#[test]
fn the_innermost_gives() {
    if no_node() {
        return;
    }
    let dir = dir("inner");
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    std::fs::write(dir.join("main.ayu"), include_str!("data/given/main.ayu")).unwrap();
    std::fs::write(dir.join("ui/ui.ayu"), include_str!("data/given/ui/ui.ayu")).unwrap();
    let clicks = [1, 0, 1, 3, 0];
    let own = pages(&dir, &[], &clicks);
    let amounts = |page: &String| -> Vec<String> {
        let shown = seen(page).into_iter();
        shown
            .filter(|t| t.contains('円') || t.contains("JPY"))
            .collect()
    };
    let shown: Vec<Vec<String>> = own.iter().map(amounts).collect();
    assert_eq!(
        shown,
        [
            // The tree's two, the second line's, and the inner `<ayu:give>`'s.
            &["10円", "11円", "5円", "JPY 1", "2円"][..],
            // (Its own, in English, when a line has one.)
            &["10円", "11円", "JPY 1", "5円", "JPY 1", "2円"],
            &["JPY 10", "JPY 11", "JPY 1", "JPY 5", "JPY 1", "2円"],
            &["JPY 10", "JPY 11", "JPY 2", "JPY 5", "JPY 1", "2円"],
            &[
                "JPY 10", "JPY 11", "JPY 2", "JPY 5", "JPY 7", "JPY 0", "JPY 1", "2円"
            ],
            &["10円", "11円", "2円", "5円", "7円", "0円", "JPY 1", "2円"],
        ]
    );
    for flags in [["--vdom"], ["--selfhost"]] {
        assert_eq!(pages(&dir, &flags, &clicks), own, "{flags:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the compiler says of `src`, a page's file, with `ui` beside it.
fn said(dir: &std::path::Path, n: usize, src: &str) -> String {
    let app = dir.join(format!("m{n}.ayu"));
    std::fs::write(&app, src).unwrap();
    let (ok, out, err) = ayu_cli(&["check", app.to_str().unwrap()]);
    let _ = std::fs::remove_file(&app);
    if ok {
        "ok".into()
    } else {
        format!("{out}{err}")
    }
}

#[test]
fn what_is_not_given_does_not_compile() {
    let dir = dir("errors");
    let give = "<ayu:give lang=${lang} ";
    assert!(ORDERS.contains(give));
    let cases = [
        (
            ORDERS.replace(give, "<ayu:give "),
            "nothing gives `lang`, which App > OrderList > OrderRow > Total needs: write `<ayu:give lang=${...}>` around <OrderList>",
        ),
        // (Outside it.)
        (
            ORDERS.replace("</ayu:give>", "</ayu:give><OrderList />"),
            "nothing gives `lang`, which App > OrderList > OrderRow > Total needs",
        ),
        // A misspelt name is not passed over.
        (
            ORDERS.replace(give, "<ayu:give lang=${lang} langs=${lang} "),
            "no part in this <ayu:give> takes `langs`: one that does marks it in its `view`, `given langs: ...`",
        ),
        (
            ORDERS.replace(give, "<ayu:give lang=${3} "),
            "type mismatch: expected Lang, found Int",
        ),
        (
            ORDERS.replace("<OrderList />", "<OrderList lang=${lang} />"),
            "<OrderList> takes no 'lang' itself, a part in it does: write `<ayu:give lang=${...}>` around <OrderList>",
        ),
        // One name, two types.
        (
            ORDERS.replace(
                "fn view(self) -> html.Html[OrderRow]",
                "fn view(self, given lang: Int) -> html.Html[OrderRow]",
            ),
            "`lang` is given as a Lang here, for Total, and as a Int for OrderRow: give one of them another name",
        ),
        (
            ORDERS.replace(give, "<ayu:give lang=${lang} lang=${lang} "),
            "<ayu:give> gives 'lang' twice",
        ),
        (
            ORDERS.replace("ayu:give", "ayu:gives"),
            "<ayu:gives>: Ayu has no tag of this name; its own is <ayu:give>",
        ),
        (
            ORDERS.replace("enum Lang", "fn f(given x: Int) -> Int = x\n\nenum Lang"),
            "`given` is for a parameter of a part's `view`",
        ),
        (
            ORDERS.replace("given lang: Lang", "given lang: html.Html[Total]"),
            "`lang` is markup, which is given to one part",
        ),
        // A name that is another value where the part is.
        (
            ORDERS
                .replace(
                    "fn view(self) -> html.Html[App] =",
                    "fn view(self) -> html.Html[App] = {\n    let r = self.lang",
                )
                .replace("</main>\n}", "</main>\n  }\n}")
                .replace(give, "<ayu:give lang=${r} ")
                .replace(
                    "<OrderList />",
                    "$for r in orders.rows key r.id { <Total amount=${r.amount} /> }",
                ),
            "<Total> is given `lang`, which <ayu:give> reads from `r`, and `r` is another value here: give one of them another name",
        ),
        // Drawn by hand.
        (
            format!("{ORDERS}\nfn drawn(o: OrderList) -> String = html.render(o.view())\n"),
            "a part inside this one needs `lang` and `notify`: show it by its tag, in `<ayu:give lang=${...} notify=${...}>`",
        ),
        // Not in a part's `view`: nothing carries it there.
        (
            format!("{ORDERS}\nfn alone() -> html.Html[()] = <p><Total amount=${{3}} /></p>\n"),
            "<Total> needs `lang`, and nothing gives it here, where the page is not a part's `view`: write lang=${...} in its tag, or `<ayu:give lang=${...}>` around <Total>",
        ),
    ];
    for (n, (src, why)) in cases.iter().enumerate() {
        let said = said(&dir, n, src);
        assert!(said.contains(why), "{n}: {why}\n{said}");
    }
    // `given` is a name like another elsewhere.
    let named = ORDERS.replace("enum Lang", "fn f(given: Int) -> Int = given\n\nenum Lang");
    assert_eq!(said(&dir, 90, &named), "ok");
    // Several things in one, and text.
    let several = ORDERS.replace("<OrderList />", "<OrderList /><p>x</p>text ${message}");
    assert_eq!(said(&dir, 91, &several), "ok");
    // A package's part says what those inside it need.
    std::fs::create_dir_all(dir.join("ui")).unwrap();
    let ui = include_str!("data/given/ui/ui.ayu")
        .replace("title: String, given lang: Lang,", "title: String,");
    std::fs::write(dir.join("ui/ui.ayu"), ui).unwrap();
    let said = said(&dir, 92, include_str!("data/given/main.ayu"));
    let why = "Money needs `lang`: another package may show Panel, so its `view` says so: `given lang: Lang`";
    assert!(said.contains(why), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
