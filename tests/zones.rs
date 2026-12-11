//! Time zones (SPEC §4, "Time zones"): `Zone`, `Zoned`, and the zones a
//! program carries.
mod common;
use common::*;

fn out(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

#[test]
fn a_zone_says_its_offset_at_a_moment() {
    let got = out(r#"pub fn main() with Stdio {
  let t = Time.date(2026, 12, 11).add(Duration.h(9))
  print("${Zone.named("Asia/Tokyo").at(t)}")
  print("${Zone.named("America/New_York").at(t)}")
  print("${Zone.utc().at(t)} ${Zone.offset(Duration.min(330)).at(t)}")
  let ny = Zone.named("America/New_York")
  // A moment past the last change the database lists: the rule after it.
  print("${ny.offset_at(Time.date(2026, 7, 1))} ${ny.offset_at(Time.date(2026, 1, 1))} ${ny.offset_at(Time.date(2060, 7, 1))}")
}
"#);
    assert_eq!(
        got,
        [
            "2026-12-11T18:00:00+09:00[Asia/Tokyo]",
            "2026-12-11T04:00:00-05:00[America/New_York]",
            "2026-12-11T09:00:00+00:00[UTC] 2026-12-11T14:30:00+05:30[+05:30]",
            "-4h0m0s -5h0m0s -4h0m0s",
        ]
    );
}

#[test]
fn a_reading_the_clocks_skip_or_show_twice() {
    let got = out(r#"pub fn main() with Stdio {
  let ny = Zone.named("America/New_York")
  let gap = Date.of(2026, 3, 8).at(2, 30)
  let twice = Date.of(2026, 11, 1).at(1, 30)
  print("${ny.resolve(gap)}")
  print("${ny.at(ny.time_of(gap))}")
  print("${ny.resolve(twice)}")
  print("${ny.at(ny.time_of(twice))}")
  print("${ny.resolve(Date.of(2026, 6, 1).at(12, 0))}")
}
"#);
    assert_eq!(
        got,
        [
            "Skipped(2026-03-08T06:30:00Z, 2026-03-08T07:30:00Z)",
            "2026-03-08T03:30:00-04:00[America/New_York]",
            "Repeated(2026-11-01T05:30:00Z, 2026-11-01T06:30:00Z)",
            "2026-11-01T01:30:00-04:00[America/New_York]",
            "Exact(2026-06-01T16:00:00Z)",
        ]
    );
}

#[test]
fn days_and_months_keep_the_clock_and_a_duration_does_not() {
    let got = out(r#"pub fn main() with Stdio {
  let ny = Zone.named("America/New_York")
  let z = ny.at(Time.date(2026, 3, 7).add(Duration.h(17)))
  print("${z}")
  print("${z.add_days(1)}")
  print("${z.add(Duration.h(24))}")
  print("${z.add_months(1)}")
  print("${z.hour()} ${z.date()} ${z.weekday()} ${z.offset()}")
}
"#);
    assert_eq!(
        got,
        [
            "2026-03-07T12:00:00-05:00[America/New_York]",
            "2026-03-08T12:00:00-04:00[America/New_York]",
            "2026-03-08T13:00:00-04:00[America/New_York]",
            "2026-04-07T12:00:00-04:00[America/New_York]",
            "12 2026-03-07 Saturday -5h0m0s",
        ]
    );
}

#[test]
fn hard_zones() {
    let got = out(r#"pub fn main() with Stdio {
  // Lord Howe moves its clocks by half an hour.
  let lh = Zone.named("Australia/Lord_Howe")
  print("${lh.offset_at(Time.date(2026, 1, 1))} ${lh.offset_at(Time.date(2026, 7, 1))} ${lh.offset_at(Time.date(2060, 1, 1))}")
  // Sydney's summer is across the new year.
  let syd = Zone.named("Australia/Sydney")
  print("${syd.offset_at(Time.date(2060, 1, 1))} ${syd.offset_at(Time.date(2060, 7, 1))}")
  // Samoa skipped 2011-12-30.
  let apia = Zone.named("Pacific/Apia")
  print("${apia.resolve(Date.of(2011, 12, 30).at(12, 0))}")
  print("${apia.at(apia.start_of(Date.of(2011, 12, 31)))}")
}
"#);
    assert_eq!(
        got,
        [
            "11h0m0s 10h30m0s 11h0m0s",
            "11h0m0s 10h0m0s",
            "Skipped(2011-12-29T22:00:00Z, 2011-12-30T22:00:00Z)",
            "2011-12-31T00:00:00+14:00[Pacific/Apia]",
        ]
    );
}

#[test]
fn rfc_9557_reads_back_and_a_wrong_offset_is_refused() {
    let got = out(r#"pub fn main() with Stdio {
  print("${Zoned.parse("2026-12-11T18:00:00+09:00[Asia/Tokyo]")}")
  print("${Zoned.parse("2026-12-11T09:00:00Z[UTC]")}")
  print("${Zoned.parse("2026-12-11T18:00:00+08:00[Asia/Tokyo]")}")
  print("${Zoned.parse("2026-12-11T18:00:00+09:00[Asia/Tokio]")}")
  print("${Zoned.parse("2026-12-11T18:00:00+09:00")}")
  let z = Zone.named("Asia/Tokyo").at(Time.unix(0))
  print("${Zoned.parse(z.to_string()) == Ok(z)}")
}
"#);
    assert_eq!(
        got,
        [
            "Ok(2026-12-11T18:00:00+09:00[Asia/Tokyo])",
            "Ok(2026-12-11T09:00:00+00:00[UTC])",
            r#"Err("the offset disagrees with Asia/Tokyo at that moment: \"2026-12-11T18:00:00+08:00[Asia/Tokyo]\"")"#,
            r#"Err("no time zone \"Asia/Tokio\" in the database: \"2026-12-11T18:00:00+09:00[Asia/Tokio]\"")"#,
            r#"Err("not a zoned time (such as \"2026-12-11T18:00:00+09:00[Asia/Tokyo]\"): \"2026-12-11T18:00:00+09:00\"")"#,
            "true",
        ]
    );
}

#[test]
fn find_takes_a_name_known_when_it_runs() {
    let got = out(r#"pub fn main() with Stdio {
  print("${Zone.find("Europe/Paris").map(fn(z: Zone) -> String { z.at(Time.date(2026, 7, 1)).to_string() })}")
  print("${Zone.find("Asia/Calcutta").map(fn(z: Zone) -> String { z.name() })}")
  print("${Zone.find("+05:45")} ${Zone.find("UTC")} ${Zone.find("Mars/Base")} ${Zone.find("+25:00")}")
}
"#);
    assert_eq!(
        got,
        [
            r#"Some("2026-07-01T02:00:00+02:00[Europe/Paris]")"#,
            r#"Some("Asia/Calcutta")"#,
            "Some(+05:45) Some(UTC) None None",
        ]
    );
}

#[test]
fn the_name_is_a_literal_the_database_has() {
    let err = compile_err(
        "pub fn main() with Stdio {\n  let n = \"Asia/Tokyo\"\n  print(\"${Zone.named(n)}\")\n}",
    );
    assert!(
        err.contains("`Zone.named` takes the zone's name written as a literal"),
        "{err}"
    );
    assert!(err.contains("Zone.find(name)"), "{err}");
    let err = compile_err("pub fn main() with Stdio { print(\"${Zone.named(\"asia/tokyo\")}\") }");
    assert!(
        err.contains("no time zone \"asia/tokyo\" in the database (tzdata ")
            && err.contains("did you mean \"Asia/Tokyo\"?"),
        "{err}"
    );
    let err = compile_err("pub fn main() with Stdio { print(\"${tz_data().len()}\") }");
    assert!(err.contains("'tz_data' is the prelude's"), "{err}");
}

/// The size of the module's data section.
fn data_size(src: &str) -> usize {
    wasmparser::Parser::new(0)
        .parse_all(&wasm(src))
        .filter_map(|p| match p {
            Ok(wasmparser::Payload::DataSection(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| r.into_iter().map(|d| d.unwrap().data.len()))
        .sum()
}

#[test]
fn a_program_carries_only_the_zones_it_can_use() {
    let none = data_size("pub fn main() with Stdio { print(\"${Time.unix(0)}\") }");
    let one = data_size(
        "pub fn main() with Stdio { print(\"${Zone.named(\"Asia/Tokyo\").at(Time.unix(0))}\") }",
    );
    let all = data_size("pub fn main() with Stdio { print(\"${Zone.find(\"Asia/Tokyo\")}\") }");
    // Asia/Tokyo is a few dozen bytes; every zone, about 100 kB.
    assert!(one > none && one < none + 1000, "none {none}, one {one}");
    assert!(all > none + 90_000, "none {none}, all {all}");
    // A function nothing calls does not count.
    let unused = data_size(
        "fn never() -> Option[Zone] = Zone.find(\"Asia/Tokyo\")\npub fn main() with Stdio { print(\"${Zone.named(\"Asia/Tokyo\").at(Time.unix(0))}\") }",
    );
    assert_eq!(unused, one);
}

/// `Zone.local()` from `TZ`, run as a program is, with that variable set.
fn local_with(tz: Option<&str>) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-zone-local-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("local.ayu");
    std::fs::write(
        &file,
        "pub fn main() with Stdio, Env, Fs, Log {\n  match Zone.local() {\n    Ok(z) => print(z.name())\n    Err(e) => print(e)\n  }\n}\n",
    )
    .unwrap();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"));
    cmd.arg("run").arg(&file);
    match tz {
        Some(tz) => cmd.env("TZ", tz),
        None => cmd.env_remove("TZ"),
    };
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    // The program's own line, not the log's JSON.
    stdout
        .lines()
        .filter(|l| !l.starts_with('{'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The log lines of a run of `Zone.local()` with `TZ`, from a `main` with
/// the capabilities `caps`.
fn local_log(tz: &str, caps: &str) -> String {
    let dir = std::env::temp_dir().join(format!("ayu-zone-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("local.ayu");
    std::fs::write(
        &file,
        format!("pub fn main() with {caps} {{\n  match Zone.local() {{\n    Ok(_) => ()\n    Err(_) => ()\n  }}\n}}\n"),
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ayu"))
        .arg("run")
        .arg(&file)
        .env("TZ", tz)
        .output()
        .unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn where_the_local_zone_came_from_is_logged() {
    let log = local_log("Asia/Tokyo", "Env, Fs, Log");
    assert!(
        log.contains("time zone Asia/Tokyo from TZ=Asia/Tokyo"),
        "{log}"
    );
    assert!(log.contains("\"source\":\"TZ=Asia/Tokyo\""), "{log}");
    let log = local_log("Mars/Base", "Env, Fs, Log");
    assert!(
        log.contains("\"level\":\"warn\"") && log.contains("Mars/Base from TZ=Mars/Base"),
        "{log}"
    );
    // Written only in a call of a function that says `Log`.
    let log = local_log("Asia/Tokyo", "Env, Fs");
    assert!(!log.contains("time zone"), "{log}");
}

#[test]
fn the_local_zone_is_tz_first() {
    assert_eq!(local_with(Some("Asia/Tokyo")), "Asia/Tokyo");
    assert_eq!(local_with(Some(":Europe/Paris")), "Europe/Paris");
    assert_eq!(
        local_with(Some("/usr/share/zoneinfo/America/New_York")),
        "America/New_York"
    );
    assert_eq!(local_with(Some("")), "UTC");
    assert_eq!(
        local_with(Some("JST-9")),
        "the host's time zone \"JST-9\" (from TZ=JST-9) is not in the database"
    );
    // Without TZ, /etc/localtime: whatever this machine says, a name the
    // database has, or why not.
    let host = local_with(None);
    assert!(
        host.contains('/') || host == "UTC" || host.starts_with("the host's time zone"),
        "{host}"
    );
}

#[test]
fn zones_and_zoned_times_are_json_strings() {
    let got = out(r#"import "std/json"
struct Meeting derives Json { zone: Zone, at: Zoned }
pub fn main() with Stdio {
  let tokyo = Zone.named("Asia/Tokyo")
  let m = Meeting { zone: tokyo, at: tokyo.at(Time.date(2026, 12, 11).add(Duration.h(9))) }
  let text = json.write(m)
  print(text)
  let back: Result[Meeting, json.Error] = json.read(text)
  match back {
    Ok(b) => print("${b.zone} ${b.at} ${b.at == m.at}")
    Err(e) => print("${e}")
  }
  let bad: Result[Meeting, json.Error] = json.read("{\"zone\": \"Mars/Base\", \"at\": \"2026-12-11T18:00:00+09:00[Asia/Tokyo]\"}")
  match bad {
    Ok(_) => print("read")
    Err(e) => print("${e}")
  }
  let off: Result[Meeting, json.Error] = json.read("{\"zone\": \"UTC\", \"at\": \"2026-12-11T18:00:00+08:00[Asia/Tokyo]\"}")
  match off {
    Ok(_) => print("read")
    Err(e) => print("${e}")
  }
}
"#);
    assert_eq!(
        got[0],
        r#"{"zone":"Asia/Tokyo","at":"2026-12-11T18:00:00+09:00[Asia/Tokyo]"}"#
    );
    assert_eq!(
        got[1],
        "Asia/Tokyo 2026-12-11T18:00:00+09:00[Asia/Tokyo] true"
    );
    assert!(got[2].contains("no time zone \"Mars/Base\""), "{}", got[2]);
    assert!(got[3].contains("the offset disagrees"), "{}", got[3]);
}
