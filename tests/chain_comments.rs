// A line that holds only a comment may stand between the steps of a method
// chain or a pipeline: the next step still goes on with the expression, and
// `ayu fmt` indents the comment as that step.
mod common;
use common::*;

const SRC: &str = "fn double(x: Int) -> Int = x * 2

pub fn main() with Stdio {
  let n = \"abc\"
    // count it
    .len()
  let m = 3
    |> double
    // twice
    // more
    |> double
  // a statement
  print(\"${n} ${m}\")
}
";

#[test]
fn a_comment_line_stands_between_steps() {
    assert_eq!(
        printed(SRC)
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>(),
        ["3 12"]
    );
}

#[test]
fn fmt_indents_the_comment_as_the_step() {
    assert_eq!(ayu::fmt::format(SRC).unwrap(), SRC);
    let flat = SRC
        .replace("    // count it", "// count it")
        .replace("    // twice", "  // twice");
    assert_eq!(ayu::fmt::format(&flat).unwrap(), SRC);
}
