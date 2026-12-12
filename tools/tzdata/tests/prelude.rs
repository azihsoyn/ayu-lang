//! The prelude's reading of the bundled zones (`src/prelude/27-zone.ayu`),
//! run as a program does: every zone's offset at a second before and at
//! each change jiff knows from 1900 to 2100, and twice a year in between,
//! is jiff's. `data.rs` checks this crate's reading of the same file; this
//! checks the one programs use, past the last change too, where the rule
//! (`rule_kind` 2: daylight saving time from one day to another) decides.

use std::fmt::Write as _;

const FROM: i16 = 1900;
const TO: i16 = 2100;

/// Each zone's moments, in Unix seconds.
fn moments(name: &str) -> Vec<i64> {
    let zone = jiff::tz::TimeZone::get(name).unwrap();
    let at = |y: i16, m: i8| {
        jiff::civil::date(y, m, 1)
            .to_zoned(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
    };
    let (from, to) = (at(FROM, 1), at(TO, 1));
    let mut times = vec![];
    for y in FROM..TO {
        times.push(at(y, 1).as_second());
        times.push(at(y, 7).as_second());
    }
    for change in zone.following(from) {
        let t = change.timestamp();
        if t >= to {
            break;
        }
        times.extend([t.as_second() - 1, t.as_second()]);
    }
    times
}

#[test]
fn every_offset_the_prelude_reads_is_what_jiff_says() {
    let zones = ayu_tzdata::bundled().unwrap();
    let dir = std::env::temp_dir().join(format!("ayu-tzdata-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let names: Vec<&String> = zones.keys().collect();
    let mut wanted = vec![];
    for (i, name) in names.iter().enumerate() {
        let theirs = jiff::tz::TimeZone::get(name).unwrap();
        let times = moments(name);
        let mut file = String::new();
        let mut want = String::new();
        for t in &times {
            let ts = jiff::Timestamp::from_second(*t).unwrap();
            if !file.is_empty() {
                file.push(' ');
                want.push(' ');
            }
            write!(file, "{t}").unwrap();
            write!(want, "{}", theirs.to_offset(ts).seconds()).unwrap();
        }
        std::fs::write(dir.join(i.to_string()), file).unwrap();
        wanted.push(want);
    }
    let list: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    std::fs::write(dir.join("names"), list.join("\n")).unwrap();

    let program = r#"
// Each zone's offset, in seconds, at each moment its file lists.
pub fn main() with Fs, Stdio {
  let dir = "DIR"
  let names = read_file("${dir}/names").unwrap_or("").split("\n")
  for (i, name) in names.enumerate() {
    let zone = Zone.find(name)
    var out: Array[String] = []
    for t in read_file("${dir}/${i}").unwrap_or("").split(" ") {
      out = out.push(match zone {
        Some(z) => "${z.offset_at(Time.unix(t.to_int().unwrap_or(0))).as_s()}"
        None => "no zone"
      })
    }
    print(out.join(" "))
  }
}
"#
    .replace("DIR", dir.to_str().unwrap());
    let wasm = ayu::compile(&program).unwrap_or_else(|e| panic!("compile error: {e}"));
    let (_, host) = ayu::runtime::run(&wasm, "main", &[], false).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let got: Vec<String> = host.output.iter().map(|v| v.to_string()).collect();
    assert_eq!(got.len(), names.len());
    let mut checked = 0;
    for ((name, want), got) in names.iter().zip(&wanted).zip(&got) {
        if want != got {
            let times = moments(name);
            let (w, g): (Vec<&str>, Vec<&str>) =
                (want.split(' ').collect(), got.split(' ').collect());
            let i = (0..w.len()).find(|&i| g.get(i) != Some(&w[i])).unwrap();
            panic!(
                "{name} at {}: jiff says {}, the prelude {:?}",
                times[i],
                w[i],
                g.get(i)
            );
        }
        checked += want.split(' ').count();
    }
    // About 600 names, each with 400 moments and two for each change.
    assert!(checked > 300_000, "{checked}");
}
