//! A string is hashed eight bytes a read, and what is left of it in two
//! reads or three (SPEC §4): for every length, the hash is SipHash-1-3 of
//! the bytes, as a reference implementation that takes them one by one
//! gives it.
mod common;

const SRC: &str = r#"
fn text(b: Bytes) -> String = b.raw_string()

// A program cannot make a `HashState` or read one, so the test takes this
// function as the prelude's too.
fn keyed(s: String, key: Int) -> Int = s.hash(HashState(key)).0

// The hash of the `n` bytes that start `seed`, `seed + 1`, ... (kept below
// 128, which is text), under `key`.
pub fn hashed(key: Int, seed: Int, n: Int) -> Int {
  var b = Bytes.new()
  var k = 0
  while k < n {
    b = b.push((seed + k * 7) % 128)
    k = k + 1
  }
  keyed(text(b), key)
}

// Of a string that is held elsewhere, and of a new one each time.
pub fn held(n: Int) -> Int {
  let key = 12345
  let s = "a key of some length that is held"
  var sum = 0
  var k = 0
  while k < n {
    sum = sum.bit_xor(keyed(s, key + k)).bit_xor(keyed(s + k.to_string(), key))
    k = k + 1
  }
  sum.bit_xor(s.len())
}
"#;

fn sip13(k0: u64, k1: u64, data: &[u8]) -> u64 {
    let mut v = [
        k0 ^ 0x736f6d6570736575,
        k1 ^ 0x646f72616e646f6d,
        k0 ^ 0x6c7967656e657261,
        k1 ^ 0x7465646279746573,
    ];
    fn round(v: &mut [u64; 4]) {
        v[0] = v[0].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(13) ^ v[0];
        v[0] = v[0].rotate_left(32);
        v[2] = v[2].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(16) ^ v[2];
        v[0] = v[0].wrapping_add(v[3]);
        v[3] = v[3].rotate_left(21) ^ v[0];
        v[2] = v[2].wrapping_add(v[1]);
        v[1] = v[1].rotate_left(17) ^ v[2];
        v[2] = v[2].rotate_left(32);
    }
    let (words, rest) = data.as_chunks::<8>();
    for c in words {
        let w = u64::from_le_bytes(*c);
        v[3] ^= w;
        round(&mut v);
        v[0] ^= w;
    }
    let mut last = (data.len() as u64 & 255) << 56;
    for (i, b) in rest.iter().enumerate() {
        last |= (*b as u64) << (8 * i);
    }
    v[3] ^= last;
    round(&mut v);
    v[0] ^= last;
    v[2] ^= 0xff;
    for _ in 0..3 {
        round(&mut v);
    }
    v[0] ^ v[1] ^ v[2] ^ v[3]
}

fn module(trace: bool) -> Vec<u8> {
    let typed = ayu::check_with_prelude_fns(SRC, ayu::Mode::Build, &["text", "keyed"])
        .unwrap_or_else(|e| panic!("compile error: {e}"));
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace,
            ..Default::default()
        },
    );
    wasmparser::validate(&wasm).expect("generated module must validate");
    wasm
}

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

#[test]
fn every_length_hashes_as_its_bytes_one_by_one() {
    for trace in [true, false] {
        let wasm = module(trace);
        for key in [0i64, 81985529216486895, -1] {
            for n in (0..=41).chain([63, 64, 65, 255, 256, 257]) {
                for seed in [1i64, 90, 127] {
                    let bytes: Vec<u8> = (0..n).map(|k| ((seed + k * 7) % 128) as u8).collect();
                    let k0 = key as u64;
                    let want = sip13(k0, k0 ^ 0x9e3779b97f4a7c15, &bytes) as i64;
                    assert_eq!(
                        call(&wasm, "hashed", &[key, seed, n]),
                        want,
                        "{n} bytes from {seed}, key {key}"
                    );
                }
            }
        }
    }
}

#[test]
fn hashing_keeps_no_memory_and_leaves_the_string() {
    let wasm = module(false);
    let (small, pages_small) = common::run_and_measure(&wasm, "held", 20);
    let (large, pages_large) = common::run_and_measure(&wasm, "held", 20000);
    assert!(small != large);
    assert_eq!(pages_small, pages_large, "memory grew with the rounds");
}
