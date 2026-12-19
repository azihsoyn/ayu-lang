// What a `Secret` held is filled with zeros when its memory is freed (SPEC
// §4): each case runs a function, then looks for the text in all of the
// module's memory.
mod common;
use common::*;

/// The programs. `made(n)` is a text that is whole only in the object it ends
/// in: not in the module's data, nor in what it was put together from.
const PROGRAM: &str = r#"
struct Login { user: String, words: Array[String] }
struct Pair { a: String, b: String }
struct Other { x: Int, y: Int }
enum Held { Two(String, Int), Gone }
// Held in one word, the tag beside the address of the text or the array.
enum Word { Num(Int), Part(Float), Text(String), All(Array[Word]) }

fn made(n: Int) -> String = "<<" + n.to_string() + "-kept-from-view>>"

// The same, with no Secret: the text is still there after.
pub fn plain(n: Int) -> Int = made(n).len()

pub fn wrapped(n: Int) -> Int = Secret.new(made(n)).expose().len()

// The variable that held it before lets go of it last.
pub fn raw_last(n: Int) -> Int {
  let raw = made(n)
  let size = {
    let key = Secret.new(raw)
    key.expose().len()
  }
  size + raw.len()
}

// What `expose()` gave does.
pub fn exposed_last(n: Int) -> Int {
  let out = Secret.new(made(n)).expose()
  let more = out.len()
  more + out.len()
}

// A part of a struct, of an array and of a constructor.
pub fn in_parts(n: Int) -> Int {
  let l = Secret.new(Login { user: "u", words: ["a", made(n)] })
  let h = Secret.new(Two(made(n), 1))
  let more = match h.expose() {
    Two(s, k) => s.len() + k
    Gone => 0
  }
  l.expose().words.len() + more
}

// In the tuples of an array, which drops them in its own loop: what
// `expose()` gave, held by two of them, and the secret itself.
pub fn in_tuples(n: Int) -> Int {
  let key = Secret.new(made(n))
  let shown = [(1, key.expose()), (2, key.expose()), (3, "a literal")]
  let hidden = [(key, 1), (Secret.new(made(n)), 2)]
  shown.fold(0, fn(sum, t) { sum + t.1.len() }) + hidden.fold(0, fn(sum, t) { sum + t.0.expose().len() })
}

// In a value held in one word, alone and in the array of another.
pub fn in_words(n: Int) -> Int {
  let one = Secret.new(Text(made(n)))
  let all = Secret.new(All([Num(1), Text(made(n)), Part(0.5), All([Text(made(n))])]))
  let size = match one.expose() {
    Text(s) => s.len()
    _ => 0
  }
  size + (match all.expose() {
    All(xs) => xs.len()
    _ => 0
  })
}

// In a list, whose tail the mark follows with a loop.
pub fn in_list(n: Int) -> Int {
  var xs: List[String] = Nil
  var i = 0
  while i < 1000 {
    xs = Cons(made(n), xs)
    i = i + 1
  }
  Secret.new(xs).expose().len()
}

// In a list built front to back, by a loop (`src/codegen/tail_cons.rs`).
fn all_made(n: Int, i: Int) -> List[String] = if i == 0 { Nil } else { Cons(made(n), all_made(n, i - 1)) }
pub fn in_list_built_forward(n: Int) -> Int = Secret.new(all_made(n, 1000)).expose().len()

// Added to: in place while there is room, then copied.
pub fn added(n: Int) -> Int {
  var s = Secret.new(made(n)).expose()
  var i = 0
  while i < 400 {
    s = s + "x"
    s = s + "a longer part"
    s = s + i.to_string()
    i = i + 1
  }
  s.len()
}

// Added to another text, which had room for it.
pub fn put_after(n: Int) -> Int {
  let key = Secret.new(made(n))
  let head = "Bearer " + key.expose()
  let again = "${head}."
  head.len() + again.len()
}

// An array that grows, held alone and shared.
pub fn grown(n: Int) -> Int {
  var b = Secret.new(made(n)).to_bytes().expose()
  var i = 0
  while i < 5000 {
    b = b.push(65)
    i = i + 1
  }
  let was = b
  b = b.push(66)
  was.len() + b.len()
}

// The memory of what was a Secret's, used again for values of another type
// and size: as any other.
pub fn used_again(n: Int) -> Int {
  var total = 0
  var i = 0
  while i < 2000 {
    let p = Secret.new(Pair { a: made(i), b: made(i + 1) }).expose()
    let o = match p {
      Pair { a, b } => Other { x: a.len(), y: b.len() }
    }
    let t = "n" + (o.x + o.y).to_string()
    let more = [o.x, o.y, i]
    total = total + t.len() + more.len() + o.x
    i = i + 1
  }
  total + n - n
}

// Every length, so that some fill their object to its last byte, and what
// comes after each one is looked at once it was added to.
pub fn to_the_brim(n: Int) -> Int {
  var bad = 0
  var k = 0
  while k < 64 {
    var s = Secret.new("k".repeat(k) + (n % 10).to_string()).expose()
    let next = "next" + k.to_string()
    s = s + "y"
    s = s + "12345678"
    s = s + 7.to_string()
    let want = "k".repeat(k) + (n % 10).to_string() + "y123456787"
    if s != want || next != "next" + k.to_string() { bad = bad + 1 }
    var b = Secret.new("b".repeat(k).to_bytes()).expose()
    let after = "after" + k.to_string()
    b = b.push(90)
    b = b.push(91)
    if b.len() != k + 2 || after != "after" + k.to_string() { bad = bad + 1 }
    k = k + 1
  }
  bad
}

// A literal is not marked or wiped: it is read again.
const word: String = "a constant"
pub fn literal(n: Int) -> Int {
  let a = Secret.new("a literal").expose().len()
  let b = Secret.new(word).expose().len()
  if word == "a constant" && "a literal".len() == 9 { a + b + n - n } else { -1 }
}
"#;

/// Makes a module use threads, so that its memory is shared and its counts
/// are atomic. Nothing calls it.
const THREADS: &str = r#"
fn job(s: String) -> Int = s.len()
pub fn threads(n: Int) -> Int with Spawn = (spawn job("${n}")).join().unwrap_or(-1)
"#;

/// Runs `func(n)`, and returns what it gave and the memory after.
fn after(wasm: &[u8], func: &str, n: i64) -> (i64, Vec<u8>) {
    let mut config = wasmtime::Config::new();
    config.wasm_threads(true);
    config.shared_memory(true);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    let mut store = wasmtime::Store::new(&engine, ());
    let mut shared = None;
    for import in module.imports() {
        if let wasmtime::ExternType::Memory(ty) = import.ty() {
            let memory = wasmtime::SharedMemory::new(&engine, ty).unwrap();
            linker
                .define(&store, import.module(), import.name(), memory.clone())
                .unwrap();
            shared = Some(memory);
        }
    }
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<i64, i64>(&mut store, func)
        .unwrap();
    let result = f.call(&mut store, n).unwrap();
    let bytes = match shared {
        // No other thread runs.
        Some(m) => m.data().iter().map(|c| unsafe { *c.get() }).collect(),
        None => {
            let memory = instance.get_memory(&mut store, "memory").unwrap();
            memory.data(&store).to_vec()
        }
    };
    (result, bytes)
}

fn holds(memory: &[u8], text: &str) -> bool {
    memory.windows(text.len()).any(|w| w == text.as_bytes())
}

fn each_case(wasm: &[u8]) {
    let n = 7_316_502_948;
    let text = "<<7316502948-kept-from-view>>";
    let len = text.len() as i64;
    // The search finds what was not wiped.
    let (got, memory) = after(wasm, "plain", n);
    assert_eq!(got, len);
    assert!(
        holds(&memory, text),
        "the text is looked for where it is not"
    );
    for (func, want) in [
        ("wrapped", len),
        ("raw_last", 2 * len),
        ("exposed_last", 2 * len),
        ("in_parts", 2 + len + 1),
        ("in_tuples", 4 * len + 9),
        ("in_words", len + 4),
        ("in_list", 1000),
        ("in_list_built_forward", 1000),
        ("added", len + 400 * (1 + 13) + 10 + 90 * 2 + 300 * 3),
        ("put_after", 2 * (7 + len) + 1),
        ("grown", 2 * (len + 5000) + 1),
    ] {
        let (got, memory) = after(wasm, func, n);
        assert_eq!(got, want, "{func}");
        assert!(!holds(&memory, text), "{func} left the text in memory");
    }
    assert_eq!(after(wasm, "to_the_brim", n).0, 0);
    assert_eq!(after(wasm, "literal", n).0, 19);
    // `made(i)` is 19 bytes and the digits of `i`.
    let digits = |i: i64| i.to_string().len() as i64;
    let want: i64 = (0..2000)
        .map(|i| {
            let (x, y) = (19 + digits(i), 19 + digits(i + 1));
            1 + digits(x + y) + 3 + x
        })
        .sum();
    assert_eq!(after(wasm, "used_again", n).0, want);
}

#[test]
fn what_a_secret_held_is_zeros_once_freed() {
    each_case(&wasm(PROGRAM));
}

/// The module that the code generator written in Ayu makes of `src`.
fn by_selfhost(name: &str, src: &str) -> Vec<u8> {
    let file = std::env::temp_dir().join(format!("ayu-secret-{name}-{}.ayu", std::process::id()));
    std::fs::write(&file, src).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["run", "selfhost/codegen", "--", file.to_str().unwrap()])
        .output()
        .unwrap();
    std::fs::remove_file(&file).unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(!text.starts_with("error"), "{text}");
    text.split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect()
}

/// The same from the compiler written in Ayu, which has no names for a
/// program without a `Secret` either.
#[test]
fn what_a_secret_held_is_zeros_once_freed_from_the_selfhost() {
    let made = by_selfhost("held", PROGRAM);
    each_case(&made);
    assert!(holds(&made, "ayu.mark[") || !holds(&made, "ayu."));
    let without = by_selfhost(
        "without",
        "pub fn f(n: Int) -> Int = (\"a\" + n.to_string()).len()",
    );
    assert!(!holds(&without, "ayu.mark"));
}

#[test]
fn what_a_secret_held_is_zeros_once_freed_with_threads() {
    each_case(&wasm(&format!("{PROGRAM}{THREADS}")));
}

/// The tuples and structs an array holds are wiped themselves, not only the
/// texts in them: an array frees those no `Secret` can hold in its own loop,
/// without looking for a mark.
#[test]
fn the_tuples_in_a_secret_array_are_wiped() {
    let n: i64 = 7_316_502_948_113;
    let program = |open: &str, close: &str, expose: &str| {
        format!(
            r#"
// A free object's first bytes are the next one's address, so the number is
// not first.
struct Card {{ name: String, number: Int }}
pub fn tuples(n: Int) -> Int {{
  let rows = {open}[(n, "a"), (n, n.to_string())]{close}
  rows{expose}.fold(0, fn(sum, t) {{ sum + t.1.len() }})
}}
pub fn structs(n: Int) -> Int {{
  let rows = {open}[Card {{ name: "a", number: n }}, Card {{ name: n.to_string(), number: n }}]{close}
  rows{expose}.fold(0, fn(sum, c) {{ sum + c.name.len() }})
}}
"#
        )
    };
    let plain = wasm(&program("", "", ""));
    let secret = wasm(&program("Secret.new(", ")", ".expose()"));
    let there = |memory: &[u8]| memory.windows(8).any(|w| w == n.to_le_bytes());
    for func in ["tuples", "structs"] {
        let (got, memory) = after(&plain, func, n);
        assert_eq!(got, 14, "{func}");
        assert!(
            there(&memory),
            "{func}: the number is looked for where it is not"
        );
        let (got, memory) = after(&secret, func, n);
        assert_eq!(got, 14, "{func}");
        assert!(!there(&memory), "{func} left the number in memory");
    }
}

/// Tasks that make, share and drop the same secrets at once.
#[test]
fn secrets_are_shared_by_tasks() {
    let src = r#"
fn job(key: Secret[String], n: Int) -> Int {
  var total = 0
  var i = 0
  while i < 2000 {
    let mine = Secret.new(key.expose())
    total = total + (mine.expose() + "!").len()
    i = i + 1
  }
  total + n
}
pub fn main() with Stdio, Spawn {
  let raw = "key-" + 12345.to_string()
  let key = Secret.new(raw)
  let a = spawn job(key, 1)
  let b = spawn job(Secret.new(raw), 2)
  let c = job(key, 3)
  let sum = a.join().unwrap_or(0) + b.join().unwrap_or(0) + c
  print("${sum} ${raw}")
}
"#;
    let out = printed(src);
    assert_eq!(
        format!("{out:?}").matches("60006 key-12345").count(),
        1,
        "{out:?}"
    );
}

/// A program that makes no `Secret` has none of it: no function that marks
/// (as the module names them), so no test for a mark either.
#[test]
fn a_program_without_a_secret_pays_nothing() {
    assert!(holds(&wasm(PROGRAM), "ayu.mark[Secret[String]]"));
    let without = wasm("pub fn f(n: Int) -> Int = (\"a\" + n.to_string()).len()");
    assert!(holds(&without, "ayu."), "the module has its names");
    assert!(!holds(&without, "ayu.mark"));
}

/// A program's own `Secret` is a struct like any other, and the prelude's,
/// which `secure_bytes` gives, is still wiped beside it.
#[test]
fn a_programs_own_secret_is_not_the_preludes() {
    let own = r#"
struct Secret { x: String }
pub fn f(n: Int) -> Int = Secret { x: "a" + n.to_string() }.x.len()
"#;
    assert!(!holds(&wasm(own), "ayu.mark"));
    let both =
        format!("{own}pub fn g(n: Int) -> Int with Random = secure_bytes(n).expose().len()\n");
    let both = wasm(&both);
    assert!(
        holds(&both, "ayu.mark[prelude:Secret[Array[Byte]]]")
            || holds(&both, "ayu.mark[prelude:Secret[Bytes]]")
    );
    assert!(!holds(&both, "ayu.mark[Secret]"));
}

/// A number is in the `Secret`'s own cell, which a function that returns it in
/// an `Option` or a `Result` must make and mark too.
#[test]
fn a_number_in_a_returned_secret_is_wiped() {
    let src = |wrap: &str| {
        format!(
            r#"
struct Plain {{ x: Int }}
impl Plain {{
  fn new(x: Int) -> Plain = Plain {{ x: x }}
  fn expose(self) -> Int = self.x
}}
fn some(n: Int) -> Option[{wrap}] = if n > 0 {{ Some({wrap0}.new(n + 1)) }} else {{ None }}
fn fine(n: Int) -> Result[{wrap}, String] = if n > 0 {{ Ok({wrap0}.new(n + 1)) }} else {{ Err("no") }}
fn number_in(o: Option[{wrap}], again: Int) -> Int = if again > 0 {{ number_in(o, again - 1) }} else {{
  match o {{
    Some(k) => k.expose()
    None => 0
  }}
}}
fn read_fine(o: Result[{wrap}, String], again: Int) -> Int = if again > 0 {{ read_fine(o, again - 1) }} else {{
  match o {{
    Ok(k) => k.expose()
    Err(_) => 0
  }}
}}
pub fn in_option(n: Int) -> Int {{
  let held = some(n)
  number_in(held, 3)
}}
pub fn in_result(n: Int) -> Int {{
  let held = fine(n)
  read_fine(held, 3)
}}
"#,
            wrap0 = wrap.split('[').next().unwrap()
        )
    };
    let n: i64 = 0x5ec2_e7a1_7316_5028;
    // The high half: a free list's link is written over the low one.
    let half = &(n + 1).to_le_bytes()[4..];
    let left = |memory: &[u8]| memory.windows(4).any(|w| w == half);
    let both: [(Vec<u8>, Vec<u8>); 2] = [
        (wasm(&src("Plain")), wasm(&src("Secret[Int]"))),
        (
            by_selfhost("plain", &src("Plain")),
            by_selfhost("number", &src("Secret[Int]")),
        ),
    ];
    for ((plain, secret), func) in both
        .iter()
        .flat_map(|b| [(b, "in_option"), (b, "in_result")])
    {
        let (got, memory) = after(plain, func, n);
        assert_eq!(got, n + 1, "{func}");
        assert!(
            left(&memory),
            "{func}: the number is looked for where it is not"
        );
        let (got, memory) = after(secret, func, n);
        assert_eq!(got, n + 1, "{func}");
        assert!(!left(&memory), "{func} left the number in memory");
    }
}

/// Runs `func` with a host that gives `answer` for a variable, for all of
/// them, for a file and for a line of input, and returns the memory after.
fn given(wasm: &[u8], func: &str, answer: &str) -> (i64, Vec<u8>) {
    use wasmtime::{Extern, ExternType, Val};
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, wasm).unwrap();
    let mut linker = wasmtime::Linker::<()>::new(&engine);
    for import in module.imports() {
        let ExternType::Func(ty) = import.ty() else {
            continue;
        };
        let answer = answer.to_string();
        let take = import.name() == "take";
        let asks = ["lookup", "list", "read"].contains(&import.name());
        if !take && !asks {
            continue;
        }
        linker
            .func_new(
                import.module(),
                import.name(),
                ty,
                move |mut caller, args, results| {
                    if take {
                        let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
                            panic!("the module exports its memory");
                        };
                        let at = args[0].unwrap_i32() as usize;
                        memory.write(&mut caller, at, answer.as_bytes()).unwrap();
                    } else {
                        results[0] = Val::I64(answer.len() as i64);
                    }
                    Ok(())
                },
            )
            .unwrap();
    }
    linker.define_unknown_imports_as_traps(&module).unwrap();
    let mut store = wasmtime::Store::new(&engine, ());
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<(), i64>(&mut store, func)
        .unwrap();
    let result = f.call(&mut store, ()).unwrap();
    let memory = instance.get_memory(&mut store, "memory").unwrap();
    (result, memory.data(&store).to_vec())
}

/// The ways in that give a `Secret` leave no copy of it: neither the file it
/// was the text of, nor the text all of the variables come in.
#[test]
fn the_ways_in_leave_no_copy() {
    let key = "dummy-value-for-this-test";
    let len = key.len() as i64;
    // Past what the link of a free list is written over.
    let left = |memory: &[u8]| holds(memory, &key[8..]);

    let plain = wasm(
        "pub fn variable() -> Int with Env = env_var(\"K\").unwrap_or(\"\").len()\n\
         pub fn file() -> Int with Fs = read_file(\"k\").unwrap_or(\"\").len()\n",
    );
    for func in ["variable", "file"] {
        let (got, memory) = given(&plain, func, key);
        assert_eq!(got, len, "{func}");
        assert!(
            left(&memory),
            "{func}: the key is looked for where it is not"
        );
    }

    let ways = wasm(
        r#"
import "std/config"
import "std/json"
struct Settings derives FromJson { db_password: Secret[String], home: String }

pub fn variable() -> Int with Env = Secret.new(env_var("K").unwrap_or("")).expose().len()
pub fn secret_file() -> Int with Fs = match read_secret_file("k") {
  Ok(key) => key.expose().len()
  Err(_) => -1
}
pub fn settings() -> Int with Env {
  let read: Result[Settings, json.Error] = config.read()
  match read {
    Ok(s) => s.db_password.expose().len() + s.home.len()
    Err(_) => -1
  }
}
"#,
    );
    for (func, answer, want) in [
        ("variable", key.to_string(), len),
        ("secret_file", key.to_string(), len),
        ("secret_file", format!("{key}\n"), len),
        ("secret_file", format!("{key}\r\n"), len),
        ("secret_file", format!("{key} \n\n"), len + 2),
        ("secret_file", String::new(), -1),
        ("secret_file", " \t\r\n".to_string(), -1),
        ("settings", format!("DB_PASSWORD\0{key}\0HOME\0/h"), len + 2),
    ] {
        let (got, memory) = given(&ways, func, &answer);
        assert_eq!(got, want, "{func} of {answer:?}");
        assert!(
            !left(&memory),
            "{func} of {answer:?} left the key in memory"
        );
    }
}

/// What the standard library makes for everyone holds no `Secret` until it is
/// given one: a program with an HTTP client, or a server, and no secret of its
/// own has none of this.
#[test]
fn a_client_without_a_key_makes_no_secret() {
    let client = |with: &str| {
        wasm(&format!(
            r#"
import "std/http"
pub fn main() with Net, Stdio {{
  match http.client(){with}.get("http://127.0.0.1:1/") {{
    Ok(r) => print("${{r.status}}")
    Err(_) => print("no")
  }}
}}
"#
        ))
    };
    assert!(!holds(&client(""), "ayu.mark"));
    assert!(holds(&client(".bearer(Secret.new(\"t\"))"), "ayu.mark"));
    let server = wasm(
        "import \"std/http\"\n\
         fn app(req: http.Request) -> http.Response = http.text(200, \"hello\")\n\
         pub fn main() -> Result[(), String] with Net, Spawn = http.serve(0, app)\n",
    );
    assert!(!holds(&server, "ayu.mark"));
}

/// An enum whose numbers are held in its word (`tests/number_word.rs`), in a
/// `Secret`: what has a cell is marked, and the numbers, which are in the
/// cell or the array around them, are wiped with it.
#[test]
fn a_secret_of_values_held_in_words_is_wiped() {
    let src = r#"
enum N { No, I(Int), F(Float), S(String), L(Array[N]) }
fn made(n: Int) -> String = "<<" + n.to_string() + "-kept-from-view>>"
fn size(v: N) -> Int = match v {
  No => 0
  I(n) => n % 10
  F(_) => 3
  S(s) => s.len()
  L(xs) => xs.len()
}
pub fn plain(n: Int) -> Int = size(L([S(made(n)), I(n)]))
pub fn text(n: Int) -> Int = size(Secret.new(S(made(n))).expose())
pub fn number(n: Int) -> Int = size(Secret.new(I(n)).expose())
pub fn large(n: Int) -> Int = size(Secret.new(I(n + 9000000000000000000)).expose())
pub fn float(n: Int) -> Int = size(Secret.new(F(n.to_float())).expose())
pub fn nothing(n: Int) -> Int = size(Secret.new(No).expose()) + n - n
pub fn nested(n: Int) -> Int = size(Secret.new(L([I(n), S(made(n)), F(0.5), L([S(made(n)), I(n)])])).expose())
// Taken apart for a value that takes its memory.
pub fn taken(n: Int) -> Int {
  let v = Secret.new(S(made(n))).expose()
  size(match v {
    S(s) => I(s.len())
    other => other
  })
}
"#;
    let n = 7_316_502_948_i64;
    let text = "<<7316502948-kept-from-view>>";
    let len = text.len() as i64;
    // As `src/types.rs` holds an Int in a word.
    let word = n | (0xFFF8_u64 << 48) as i64;
    let held = &word.to_le_bytes()[..];
    for wasm in [wasm(src), wasm(&format!("{src}{THREADS}"))] {
        let (got, memory) = after(&wasm, "plain", n);
        assert_eq!(got, 2);
        assert!(
            holds(&memory, text) && memory.windows(8).any(|w| w == held),
            "they are looked for where they are not"
        );
        for (func, want) in [
            ("text", len),
            ("number", 8),
            ("large", 8),
            ("float", 3),
            ("nothing", 0),
            ("nested", 4),
            ("taken", len % 10),
        ] {
            let (got, memory) = after(&wasm, func, n);
            assert_eq!(got, want, "{func}");
            assert!(!holds(&memory, text), "{func} left the text in memory");
            assert!(
                !memory.windows(8).any(|w| w == held),
                "{func} left the number in memory"
            );
        }
    }
}
