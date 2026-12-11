//! The bundled time zones: written in full, read back the same, up to
//! date, and saying what another implementation (jiff) says of every zone.

use ayu_tzdata::{Rule, Zone};

#[test]
fn zones_bin_is_what_the_generator_writes() {
    let made = ayu_tzdata::generate().unwrap();
    let kept = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src/tzdata/zones.bin"
    ))
    .expect("src/tzdata/zones.bin: run `cargo run -p ayu-tzdata`");
    assert!(
        made == kept,
        "src/tzdata/zones.bin is out of date: run `cargo run -p ayu-tzdata`"
    );
    let version = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src/tzdata/VERSION"
    ))
    .unwrap();
    assert_eq!(version.trim(), ayu_tzdata::version());
}

#[test]
fn every_zone_reads_back_as_it_was_written() {
    let zones = ayu_tzdata::bundled().unwrap();
    let data = ayu_tzdata::write(ayu_tzdata::version(), &zones);
    let (version, back) = ayu_tzdata::read(&data).unwrap();
    assert_eq!(version, ayu_tzdata::version());
    assert_eq!(back.len(), zones.len());
    for (name, zone) in back {
        assert_eq!(&zone, &zones[&name], "{name}");
    }
}

/// Every zone's offset, every 6 hours from 1900 to 2100 and at a second
/// before and after each of its changes, is jiff's.
#[test]
fn every_offset_is_what_jiff_says() {
    let zones = ayu_tzdata::bundled().unwrap();
    let from = ayu_tzdata::days_from_civil(1900, 1, 1) * 86400;
    let to = ayu_tzdata::days_from_civil(2100, 1, 1) * 86400;
    let mut checked = 0u64;
    for (name, zone) in &zones {
        let theirs = jiff::tz::TimeZone::get(name).unwrap();
        let mut times: Vec<i64> = (from..to).step_by(6 * 3600).collect();
        for (at, _) in &zone.changes {
            times.extend([at - 1, *at, at + 1]);
        }
        for t in times {
            let ts = jiff::Timestamp::from_second(t).unwrap();
            let want = theirs.to_offset(ts).seconds() as i64;
            assert_eq!(zone.offset_at(t), want, "{name} at {t}");
            checked += 1;
        }
    }
    assert!(checked > 100_000_000 / 1000, "{checked}");
}

#[test]
fn the_rules_of_some_zones() {
    let zones = ayu_tzdata::bundled().unwrap();
    // No daylight saving time in Tokyo, and none to come.
    assert_eq!(zones["Asia/Tokyo"].rule, Rule::Fixed(9 * 3600));
    // New York: from the second Sunday of March to the first of November.
    let Rule::Dst { std, dst, .. } = &zones["America/New_York"].rule else {
        panic!("New York keeps daylight saving time");
    };
    assert_eq!((*std, *dst), (-5 * 3600, -4 * 3600));
    // Lord Howe Island moves half an hour.
    let Rule::Dst { std, dst, .. } = &zones["Australia/Lord_Howe"].rule else {
        panic!("Lord Howe keeps daylight saving time");
    };
    assert_eq!(dst - std, 1800);
    // Links share their zone's data.
    assert_eq!(zones["Asia/Calcutta"], zones["Asia/Kolkata"]);
    let _: &Zone = &zones["UTC"];
}

#[test]
fn samoa_skipped_a_day() {
    // Apia went from UTC-10 to UTC+14 at the end of 2011-12-29, local:
    // 2011-12-30 never happened there.
    let zones = ayu_tzdata::bundled().unwrap();
    let apia = &zones["Pacific/Apia"];
    let change = ayu_tzdata::days_from_civil(2011, 12, 30) * 86400 + 10 * 3600;
    assert_eq!(apia.offset_at(change - 1), -10 * 3600);
    assert_eq!(apia.offset_at(change), 14 * 3600);
}
