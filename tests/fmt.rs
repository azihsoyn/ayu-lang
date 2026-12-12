//! `ayu fmt`: the layout it gives, and that it keeps what code means.

use ayu::fmt::format;

#[test]
fn formats_spacing_indentation_and_blank_lines() {
    let src = r#"   // header


struct  Pair[A,B]  derives Eq{a:A,b:B}
fn  f(x:Int)->Int{
      let y=x*2   // double


  y+1 }
fn g[T: Show](xs:List[T],n :Int)->Option[(Int,String)] with Stdio{
  for (i,x) in xs.enumerate(){ if i> n{break}
   print("${x}  ${ i + 1 }")
  }
  let r=0..n+1
  let t=( -n , "a" )
  if !(n==0)&&-n< 0 { return Some(t) }
  let z = [1,-2, 3].map(fn(v:Int)->Int{v*-1})
  match t{(a,b)=>None,}
}
fn h(o: Option[Int]) -> Option[Int] { let v = o? ; Some(v - 1); }
fn k() -> Int { ?todo };


"#;
    let want = r#"// header

struct Pair[A, B] derives Eq { a: A, b: B }
fn f(x: Int) -> Int {
  let y = x * 2 // double

  y + 1
}
fn g[T: Show](xs: List[T], n: Int) -> Option[(Int, String)] with Stdio {
  for (i, x) in xs.enumerate() {
    if i > n { break }
    print("${x}  ${ i + 1 }")
  }
  let r = 0..n + 1
  let t = (-n, "a")
  if !(n == 0) && -n < 0 { return Some(t) }
  let z = [1, -2, 3].map(fn(v: Int) -> Int { v * -1 })
  match t { (a, b) => None, }
}
fn h(o: Option[Int]) -> Option[Int] { let v = o?; Some(v - 1) }
fn k() -> Int { ?todo }
"#;
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format(want).unwrap(), want);
}

#[test]
fn indents_continued_lines() {
    let src = r#"fn names(headers: String) -> String =
headers
.split("\r\n")
.map(fn(line: String) -> String {
match line.find(":") {
Some(i) => line.substring(0, i)
None =>
line
}
})
.join(",")

fn clamp(x: Int, lo: Int, hi: Int) -> Int
requires lo <= hi
ensures lo <= result && result <= hi
{
if x < lo { lo } else { if x > hi { hi } else { x } }
}

fn both(a: Bool, b: Bool) -> Bool =
a &&
b
"#;
    let want = r#"fn names(headers: String) -> String =
  headers
    .split("\r\n")
    .map(fn(line: String) -> String {
      match line.find(":") {
        Some(i) => line.substring(0, i)
        None =>
          line
      }
    })
    .join(",")

fn clamp(x: Int, lo: Int, hi: Int) -> Int
  requires lo <= hi
  ensures lo <= result && result <= hi
{
  if x < lo { lo } else { if x > hi { hi } else { x } }
}

fn both(a: Bool, b: Bool) -> Bool =
  a &&
    b
"#;
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format(want).unwrap(), want);
}

#[test]
fn aligns_comments_after_code() {
    let src = "fn main() with Stdio {\n  print(1) // one\n  print(100)   // a hundred\n\n  print(2)       // two\n}\n";
    let want = "fn main() with Stdio {\n  print(1)   // one\n  print(100) // a hundred\n\n  print(2) // two\n}\n";
    assert_eq!(format(src).unwrap(), want);
}

#[test]
fn keeps_comments_in_blocks_and_at_the_end() {
    let src = "fn f() -> Int {\n\n  // why\n  1\n  // after\n\n}\n// the end";
    let want = "fn f() -> Int {\n  // why\n  1\n  // after\n}\n// the end\n";
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format("").unwrap(), "");
}

#[test]
fn reports_what_does_not_lex() {
    let err = format("fn f() = 1 # 2").unwrap_err();
    assert!(
        err.message.contains("unexpected character '#'"),
        "{}",
        err.message
    );
}

/// A `-` that starts a line begins a statement, so it is unary even after a
/// block's `}`: it stays `-1`, not `- 1`.
#[test]
fn a_minus_that_starts_a_line_is_unary() {
    let src = "fn g(x: Int) -> Int {\n  while x > 0 {\n    return 2\n  }\n  -1\n}\n";
    assert_eq!(format(src).unwrap(), src);
    let src = "fn h(x: Int) -> Int {\n  let y = x -\n    1\n  y - 1\n}\n";
    assert_eq!(format(src).unwrap(), src);
}

/// Every .ayu file of the repository is formatted, and formatting it again
/// changes nothing; so `ayu fmt --check` passes on them.
#[test]
fn the_repository_is_formatted() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "ayu") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    for dir in ["examples", "src", "tests/data"] {
        walk(std::path::Path::new(dir), &mut files);
    }
    assert!(files.len() > 20);
    for file in files {
        let src = std::fs::read_to_string(&file).unwrap();
        let out = format(&src).unwrap_or_else(|e| panic!("{}: {}", file.display(), e.message));
        assert_eq!(out, src, "{} is not formatted", file.display());
    }
}

#[test]
fn a_school_deadline_is_written_like_a_call() {
    let src = "fn f() with Clock {\n  school ( deadline : Duration.ms ( 5 ) ) { () }\n}\n";
    assert_eq!(
        format(src).unwrap(),
        "fn f() with Clock {\n  school(deadline: Duration.ms(5)) { () }\n}\n"
    );
}

#[test]
fn formats_derived_structs() {
    let src = "struct NewUser=User   omit( id ,created_at )derives Json\n@json(strict)\npub struct  Page[T] = Paged[ T ] pick(items,total)  partial derives Eq , Show;\nstruct Patch = lib.User partial\n";
    let want = "struct NewUser = User omit(id, created_at) derives Json\n@json(strict)\npub struct Page[T] = Paged[T] pick(items, total) partial derives Eq, Show\nstruct Patch = lib.User partial\n";
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format(want).unwrap(), want);
    // Several parts, and renames.
    let src = "struct OrderLine=Order pick( id,total )+User   pick(id  as  user_id,email)\nstruct Row = Order+lib.User pick(email) partial derives FromJson\nstruct Wide = Order +\nUser pick(\nid as user_id,\nemail\n)\n";
    // A line end separates the names: the `,` at the end of the line goes.
    let want = "struct OrderLine = Order pick(id, total) + User pick(id as user_id, email)\nstruct Row = Order + lib.User pick(email) partial derives FromJson\nstruct Wide = Order +\n  User pick(\n    id as user_id\n    email\n  )\n";
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format(want).unwrap(), want);
}

#[test]
fn formats_struct_patterns() {
    let src = "fn f(p: Patch) -> Int {\n  let Patch{plan,email :_}=p\n  match p {\n    Patch {plan:Some( n ),\n    email} => n\n    db.Row{ id , value:(a,_) } => a\n  }\n}\n";
    let want = "fn f(p: Patch) -> Int {\n  let Patch { plan, email: _ } = p\n  match p {\n    Patch {\n      plan: Some(n),\n      email\n    } => n\n    db.Row { id, value: (a, _) } => a\n  }\n}\n";
    assert_eq!(format(src).unwrap(), want);
    assert_eq!(format(want).unwrap(), want);
}

/// Array patterns: a space after each comma, none inside `..rest`; what is
/// formatted formats to itself.
#[test]
fn formats_array_patterns() {
    let src = "fn f(a: Array[Int]) -> Int = match a {\n  []=>0,\n  [ x ]=>x,\n  [x,y,]=>x+y,\n  [first,..rest]=>first+rest.len(),\n  [..init,last] if last>0=>init.len(),\n  [first,..,last]=>first+last,\n  [ .. ]=>1,\n}\n";
    // The `,` after the last element of a list on one line goes.
    let expected = "fn f(a: Array[Int]) -> Int = match a {\n  [] => 0,\n  [x] => x,\n  [x, y] => x + y,\n  [first, ..rest] => first + rest.len(),\n  [..init, last] if last > 0 => init.len(),\n  [first, .., last] => first + last,\n  [..] => 1,\n}\n";
    let once = format(src).unwrap();
    assert_eq!(once, expected);
    assert_eq!(format(&once).unwrap(), once);
}
