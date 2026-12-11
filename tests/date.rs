//! `Date` and `DateTime` (SPEC §4, "Dates on the wall").
mod common;
use common::*;

fn out(src: &str) -> Vec<String> {
    printed(src).iter().map(|v| v.to_string()).collect()
}

#[test]
fn a_date_counts_days_of_the_calendar() {
    let got = out(r#"pub fn main() with Stdio {
  let d = Date.of(2026, 1, 31)
  print("${d}")
  print("${d.weekday()} ${d.year_day()} ${d.year()} ${d.month()} ${d.day()}")
  print("${d.add_months(1)} ${Date.of(2024, 2, 29).add_years(1)} ${d.add_days(-31)}")
  print("${d.days_until(Date.of(2026, 12, 31))} ${Date.of(2026, 12, 31).days_until(d)}")
  print("${Date.of(1, 1, 1).weekday()} ${Date.of(9999, 12, 31).weekday()}")
  print("${d < Date.of(2026, 2, 1)} ${d == Date.of(2026, 1, 31)}")
  print("${Time.unix(-1).utc_date()} ${Date.of(1969, 12, 31).start_utc()}")
}
"#);
    assert_eq!(
        got,
        [
            "2026-01-31",
            "Saturday 31 2026 1 31",
            "2026-02-28 2025-02-28 2025-12-31",
            "334 -334",
            "Monday Friday",
            "true true",
            "1969-12-31 1969-12-31T00:00:00Z",
        ]
    );
}

#[test]
fn a_date_is_read_from_its_one_form() {
    let got = out(r#"pub fn main() with Stdio {
  print("${Date.parse("2026-12-31")}")
  print("${Date.parse("2026-02-29")}")
  print("${Date.parse("2026-1-1")}")
  print("${Date.parse("0000-01-01")}")
}
"#);
    assert_eq!(
        got,
        [
            "Ok(2026-12-31)",
            r#"Err("no such day: \"2026-02-29\"")"#,
            r#"Err("not a date (such as \"2026-12-31\"): \"2026-1-1\"")"#,
            r#"Err("no such day: \"0000-01-01\"")"#,
        ]
    );
}

#[test]
fn a_day_that_does_not_exist_fails_the_contract() {
    let src = "fn day(m: Int) -> Date = Date.of(2026, m, 30)\npub fn main() with Stdio {\n  print(\"${day(2)}\")\n}";
    let err = match compile(src) {
        Err(e) => e.to_string(),
        Ok(_) => run_err(src, "main", &[]),
    };
    assert!(
        err.contains("requires") || err.contains("contract"),
        "{err}"
    );
}

#[test]
fn a_date_time_is_the_wall_clock() {
    let got = out(r#"pub fn main() with Stdio {
  let dt = Date.of(2026, 1, 31).at(9, 30)
  print("${dt} ${dt.add(Duration.ms(1500))} ${dt.add(Duration.h(24))}")
  print("${dt.hour()} ${dt.minute()} ${dt.second()} ${dt.date()} ${dt.weekday()}")
  print("${dt.add_months(1)} ${dt.in_utc()} ${dt.in_utc().utc_date_time() == dt}")
  print("${DateTime.parse("2026-12-31T23:59:59.25")}")
  print("${DateTime.parse("2026-12-31T09:00:00Z")}")
  print("${DateTime.parse("2026-12-31T09:00:00+09:00")}")
  print("${DateTime.parse("2026-12-31 09:00:00")}")
  print("${DateTime.parse("1969-12-31T23:00:00").map(fn(d: DateTime) -> Int { d.hour() })}")
}
"#);
    assert_eq!(
        got,
        [
            "2026-01-31T09:30:00 2026-01-31T09:30:01.5 2026-02-01T09:30:00",
            "9 30 0 2026-01-31 Saturday",
            "2026-02-28T09:30:00 2026-01-31T09:30:00Z true",
            "Ok(2026-12-31T23:59:59.25)",
            r#"Err("a date and time has no offset; with one it is a Time (Time.parse_rfc3339): \"2026-12-31T09:00:00Z\"")"#,
            r#"Err("a date and time has no offset; with one it is a Time (Time.parse_rfc3339): \"2026-12-31T09:00:00+09:00\"")"#,
            r#"Err("not a date and time (such as \"2026-12-31T09:00:00\"): \"2026-12-31 09:00:00\"")"#,
            "Ok(23)",
        ]
    );
}

#[test]
fn json_is_the_string_they_show_as() {
    let got = out(r#"import "std/json"

struct Event derives ToJson, FromJson { day: Date, at: DateTime }

pub fn main() with Stdio {
  let e = Event { day: Date.of(2026, 12, 31), at: Date.of(2026, 12, 31).at(9, 0) }
  let text = json.write(e)
  print(text)
  let back: Result[Event, json.Error] = json.read(text)
  match back {
    Ok(back) => print("${back.day == e.day && back.at == e.at}")
    Err(err) => print("${err}")
  }
  let bad: Result[Event, json.Error] = json.read("{\"day\": \"2026-02-30\", \"at\": \"2026-12-31T09:00:00\"}")
  match bad {
    Ok(_) => print("decoded")
    Err(err) => print("${err}")
  }
}
"#);
    assert_eq!(got[0], r#"{"day":"2026-12-31","at":"2026-12-31T09:00:00"}"#);
    assert_eq!(got[1], "true");
    assert!(got[2].contains("no such day"), "{}", got[2]);
}
