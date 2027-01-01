//! The text of a `Float` (`src/prelude/07-float-text.ayu`, SPEC §4): its 15
//! significant digits, correctly rounded, whichever way they are found.
//! Rust's `{:.14e}`, which is exact, says what they are.
/// What `x` is shown as, by the rules of SPEC §4.
fn shown(x: f64) -> String {
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let text = format!("{:.14e}", x.abs());
    let (m, e) = text.split_once('e').unwrap();
    let e: i32 = e.parse().unwrap();
    let all = m.replace('.', "");
    let d = match all.trim_end_matches('0') {
        "" => "0",
        d => d,
    };
    let n = d.len() as i32;
    let zeros = |n: i32| "0".repeat(n as usize);
    if !(-5..15).contains(&e) {
        let rest = if n > 1 { &d[1..] } else { "0" };
        format!("{sign}{}.{rest}e{e}", &d[..1])
    } else if e < 0 {
        format!("{sign}0.{}{d}", zeros(-e - 1))
    } else if n > e + 1 {
        let (whole, rest) = d.split_at(e as usize + 1);
        format!("{sign}{whole}.{rest}")
    } else {
        format!("{sign}{d}{}.0", zeros(e + 1 - n))
    }
}

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 ^ (self.0 >> 29)
    }
}

#[test]
fn a_float_is_shown_with_its_15_digits_correctly_rounded() {
    let mut xs = vec![
        0.0,
        -0.0,
        f64::MIN_POSITIVE,
        f64::MAX,
        f64::from_bits(1),
        0.1 + 0.2,
        1e15 - 0.5,
        999_999_999_999_999.9,
        123_456_789_012_344.5,
        123_456_789_012_345.5,
    ];
    // Near each power of ten, where the exponent is easily taken one off:
    // `9.999999999999995e-214` was shown as `1.0e-213`.
    for k in -323..309 {
        let ten: f64 = format!("1e{k}").parse().unwrap();
        xs.extend((-2i64..=2).filter_map(|d| {
            let x = f64::from_bits((ten.to_bits() as i64 + d) as u64);
            (x > 0.0).then_some(x)
        }));
        for m in [
            "9.999999999999994",
            "9.999999999999995",
            "1.000000000000005",
        ] {
            xs.push(format!("{m}e{k}").parse().unwrap());
        }
    }
    // Any bits; few digits, as people write; and whole numbers.
    let mut draw = Draw(7);
    for _ in 0..3000 {
        xs.push(f64::from_bits(draw.next()));
        let places = 10f64.powi((draw.next() % 9) as i32);
        xs.push((draw.next() % 1_000_000_000) as f64 / places);
        xs.push((draw.next() >> (draw.next() % 64)) as f64);
        xs.push(-((draw.next() >> 12) as f64) / (1u64 << (draw.next() % 60)) as f64);
    }
    xs.retain(|x| x.is_finite());
    let list: Vec<String> = xs
        .iter()
        .map(|x| match x.to_bits() as i64 {
            i64::MIN => "(-9223372036854775807 - 1)".to_string(),
            n => n.to_string(),
        })
        .collect();
    // (In parts: one list of them all is a long function.)
    let parts: Vec<String> = list
        .chunks(1000)
        .map(|part| {
            format!(
                "  for n in [{}] {{\n    print(float(n))\n  }}\n",
                part.join(", ")
            )
        })
        .collect();
    let src = format!(
        "fn float(n: Int) -> Float = n.raw_float()\n\npub fn main() with Stdio {{\n{}}}\n",
        parts.concat()
    );
    let typed = ayu::check_with_prelude_fns(&src, ayu::Mode::Build, &["float"]).unwrap();
    let wasm = ayu::generate(&typed);
    let out = ayu::runtime::run(&wasm, "main", &[], false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .1
        .output;
    assert_eq!(out.len(), xs.len());
    for (x, got) in xs.iter().zip(&out) {
        assert_eq!(got.to_string(), shown(*x), "{x:e}");
    }
}
