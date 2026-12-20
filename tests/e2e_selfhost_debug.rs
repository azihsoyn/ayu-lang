// Debug runs (SPEC §12.12) of the modules that the compiler written in Ayu
// makes: the host turns the switch on, as in the Rust compiler's.
mod common;
use ayu::runtime::{RunOptions, run_with};
use common::*;

const DETAILED: &str = r#"
struct ParseError derives Eq { message: String, found: String }
impl Show for ParseError { fn to_string(self) -> String = self.message }
impl Detailed for ParseError { fn detailed(self) -> String = "${self.message}: ${self.found}" }

pub fn direct() {
  assert_eq(ParseError { message: "m", found: "1" }, ParseError { message: "m", found: "2" })
}
pub fn in_an_option() {
  assert_eq(Some(ParseError { message: "m", found: "1" }), None)
}
"#;

#[test]
fn debug_runs_say_the_same() {
    let made = by_selfhost("debug", DETAILED);
    wasmparser::validate(&made).expect("generated module must validate");
    let rust = wasm(DETAILED);
    for name in ["direct", "in_an_option"] {
        let said = [false, true].map(|debug| {
            let of = |m: &[u8]| {
                let options = RunOptions {
                    debug,
                    ..RunOptions::default()
                };
                run_with(m, name, &[], options).err().unwrap().to_string()
            };
            assert_eq!(of(&made), of(&rust), "{name}, debug: {debug}");
            of(&made)
        });
        assert_ne!(said[0], said[1], "{name}");
    }
}
