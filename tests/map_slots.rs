//! A `Map`'s index keeps the top half of each entry's hash beside its place
//! (the prelude's `map_slot`), so a search passes other entries without
//! reading them. Whatever the hashes are (all the same, the same below and
//! different above, the same above and different below, or negative), a map
//! holds what was put in it.
mod common;

fn call(wasm: &[u8], name: &str, args: &[i64]) -> i64 {
    ayu::runtime::run(wasm, name, args, false)
        .unwrap_or_else(|e| panic!("{e:#}"))
        .0
        .expect("a result")
}

const SRC: &str = r#"
// A key whose hash the test chooses: `kind` says how keys collide.
struct Key { id: Int, kind: Int }

impl Eq for Key { fn eq(self, other: Key) -> Bool = self.id == other.id }
impl Ord for Key { fn compare(self, other: Key) -> Int = self.id - other.id }
impl Hash for Key {
  fn hash(self, state: HashState) -> HashState = chosen(self, state)
}

// A program cannot make a `HashState`, so the test takes this function as
// the prelude's (`ayu::check_with_prelude_fns`).
fn chosen(key: Key, state: HashState) -> HashState =
  HashState(
    if key.kind == 0 {
      // Every key the same hash.
      42
    } else if key.kind == 1 {
      // The same slot for all, and tops that differ.
      key.id * 4294967296 + 5
    } else if key.kind == 2 {
      // The same top for all, and slots that differ.
      7 * 4294967296 + key.id
    } else if key.kind == 3 {
      // Negative, and four keys to a hash.
      0 - (key.id / 4) * 1000003 * 4294967296 - key.id / 4
    } else {
      key.id.hash(state).0
    }
  )

fn draw(state: Int) -> Int = (state * 1103515245 + 12345) % 2147483648

// Random inserts, removals, updates and lookups of `keys` keys, on a map
// and on an array with a value (or -1) for each key: how often they differ.
pub fn steps(seed: Int, n: Int, keys: Int, kind: Int) -> Int {
  var state = seed
  var m: Map[Key, Int] = Map.new()
  var model = Array.filled(keys, -1)
  var held = 0
  var wrong = 0
  var k = 0
  while k < n {
    state = draw(state)
    let r = (state / 65536) % 10
    state = draw(state)
    let id = (state / 65536) % keys
    let key = Key { id: id, kind: kind }
    if r < 4 {
      m = m.insert(key, k)
      if model.at(id) < 0 {
        held = held + 1
      }
      model = model.set(id, k)
    } else if r < 7 {
      m = m.remove(key)
      if model.at(id) >= 0 {
        held = held - 1
      }
      model = model.set(id, -1)
    } else if r == 7 {
      m = m.update(key, fn(old: Option[Int]) -> Int { old.unwrap_or(0) + 1 })
      if model.at(id) < 0 {
        held = held + 1
        model = model.set(id, 1)
      } else {
        model = model.set(id, model.at(id) + 1)
      }
    } else {
      let want = model.at(id)
      if m.get(key).unwrap_or(-1) != want || m.contains(key) != (want >= 0) {
        wrong = wrong + 1
      }
    }
    if m.len() != held {
      wrong = wrong + 1
    }
    k = k + 1
  }
  // Every key at the end, and the keys in order.
  var id = 0
  while id < keys {
    if m.get(Key { id: id, kind: kind }).unwrap_or(-1) != model.at(id) {
      wrong = wrong + 1
    }
    id = id + 1
  }
  var last = -1
  for key in m.keys() {
    if key.id <= last || model.at(key.id) < 0 {
      wrong = wrong + 1
    }
    last = key.id
  }
  wrong
}
"#;

#[test]
fn a_map_holds_what_was_put_in_it_whatever_the_hashes() {
    let typed = ayu::check_with_prelude_fns(SRC, ayu::Mode::Build, &["chosen"]).unwrap();
    let wasm = ayu::generate_with(
        &typed,
        ayu::codegen::Options {
            trace: false,
            ..Default::default()
        },
    );
    for kind in 0..5 {
        for (seed, keys) in [(1, 3), (22, 40), (333, 500)] {
            assert_eq!(
                call(&wasm, "steps", &[seed, 6000, keys, kind]),
                0,
                "hashes of kind {kind}, {keys} keys, seed {seed}"
            );
        }
    }
}
