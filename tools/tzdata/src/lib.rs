//! The time zones Ayu bundles: the IANA Time Zone Database, read from the
//! TZif data of `jiff-tzdb` and written in a smaller form of Ayu's own,
//! `src/tzdata/zones.bin`. README.md describes the form.
//!
//! What a zone says is kept whole: every offset it had and when it changed,
//! and the rule for every time after its last change. Abbreviations
//! (`JST`, `CST`) are not kept: one names several zones, and nothing prints
//! them.
//!
//! Where the data comes from, and its terms:
//!
//! - The IANA Time Zone Database, <https://www.iana.org/time-zones>, in the
//!   public domain. Its release is `version()` (written to
//!   `src/tzdata/VERSION`).
//! - Compiled to TZif with `zic` by the `jiff-tzdb` crate
//!   (<https://crates.io/crates/jiff-tzdb>, by Andrew Gallant, from
//!   <https://github.com/BurntSushi/jiff>), dual-licensed under the
//!   Unlicense or MIT, and used here under the Unlicense.
//! - `zones.bin` is this crate's rewriting of that data, under the
//!   repository's license.

use std::collections::BTreeMap;

/// The first bytes of the file, and the version of its form.
pub const MAGIC: &[u8; 4] = b"AYTZ";
pub const FORM: u8 = 1;

/// A zone: its offsets, when it changed from one to another, and the rule
/// after its last change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// Each offset from UTC the zone had, in seconds, and whether it was
    /// daylight saving time.
    pub types: Vec<(i64, bool)>,
    /// The offset before the first change.
    pub initial: usize,
    /// Each change: the moment (Unix seconds) and the offset from then on.
    pub changes: Vec<(i64, usize)>,
    /// What holds after the last change.
    pub rule: Rule,
}

/// What a zone does after its last listed change (RFC 8536's footer, a
/// POSIX TZ string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rule {
    /// The offset of the last change stays.
    None,
    /// One offset, all year.
    Fixed(i64),
    /// Standard time, and daylight saving time from `start` to `end`, each
    /// a day of the year and a time of day in the local time then.
    Dst {
        std: i64,
        dst: i64,
        start: When,
        end: When,
    },
}

/// A day of the year in a POSIX TZ rule, and the time of day (seconds,
/// which RFC 8536 lets be negative or past a day).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct When {
    pub day: Day,
    pub time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Day {
    /// `Mm.w.d`: weekday `d` (0 is Sunday) of week `w` (1 to 5, 5 the
    /// last) of month `m`.
    Month { month: u8, week: u8, weekday: u8 },
    /// `Jn`: day `n` (1 to 365), February 29 never counted.
    Julian(u16),
    /// `n`: day `n` (0 to 365), February 29 counted.
    Zero(u16),
}

/// Reads one zone's TZif data (RFC 8536), version 2 or later.
pub fn read_tzif(data: &[u8]) -> Result<Zone, String> {
    let mut r = Reader { data, at: 0 };
    let v1 = header(&mut r)?;
    // The version 1 data, with 4-byte times, is skipped.
    r.skip(
        v1.timecnt * 5 + v1.typecnt * 6 + v1.charcnt + v1.leapcnt * 8 + v1.isstdcnt + v1.isutcnt,
    )?;
    let h = header(&mut r)?;
    if h.version < b'2' {
        return Err("TZif version 1 has no 64-bit data".into());
    }
    if h.leapcnt != 0 {
        return Err("leap seconds are not kept".into());
    }
    let mut times = Vec::with_capacity(h.timecnt);
    for _ in 0..h.timecnt {
        times.push(r.i64()?);
    }
    let mut indexes = Vec::with_capacity(h.timecnt);
    for _ in 0..h.timecnt {
        indexes.push(r.u8()? as usize);
    }
    let mut types = Vec::with_capacity(h.typecnt);
    for _ in 0..h.typecnt {
        let utoff = r.i32()? as i64;
        let isdst = r.u8()? != 0;
        let _abbr = r.u8()?;
        types.push((utoff, isdst));
    }
    r.skip(h.charcnt + h.isstdcnt + h.isutcnt)?;
    let footer = r.rest();
    let footer = footer
        .strip_prefix(b"\n")
        .and_then(|f| f.strip_suffix(b"\n"))
        .ok_or("the footer is not between line breaks")?;
    let footer = std::str::from_utf8(footer).map_err(|_| "the footer is not text")?;
    if indexes.iter().any(|&i| i >= types.len()) {
        return Err("a change names an offset there is not".into());
    }
    // Offsets no change uses, other than the first, are dropped, and the
    // rest kept in their order.
    let mut used = vec![false; types.len()];
    used[0] = true;
    for &i in &indexes {
        used[i] = true;
    }
    let mut new_index = vec![0usize; types.len()];
    let mut kept = Vec::new();
    for (i, t) in types.iter().enumerate() {
        if used[i] {
            new_index[i] = kept.len();
            kept.push(*t);
        }
    }
    let changes = times
        .into_iter()
        .zip(indexes)
        .map(|(t, i)| (t, new_index[i]))
        .collect();
    Ok(Zone {
        types: kept,
        initial: 0,
        changes,
        rule: posix(footer)?,
    })
}

struct Header {
    version: u8,
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn header(r: &mut Reader) -> Result<Header, String> {
    if r.take(4)? != b"TZif" {
        return Err("not TZif".into());
    }
    let version = r.u8()?;
    r.skip(15)?;
    let mut n = [0usize; 6];
    for c in &mut n {
        *c = r.u32()? as usize;
    }
    Ok(Header {
        version,
        isutcnt: n[0],
        isstdcnt: n[1],
        leapcnt: n[2],
        timecnt: n[3],
        typecnt: n[4],
        charcnt: n[5],
    })
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("too long")?;
        let s = self.data.get(self.at..end).ok_or("TZif data ends early")?;
        self.at = end;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn rest(&mut self) -> &'a [u8] {
        let s = &self.data[self.at..];
        self.at = self.data.len();
        s
    }
}

/// A POSIX TZ string, as RFC 8536 §3.3 extends it: `JST-9`,
/// `EST5EDT,M3.2.0,M11.1.0`, `<+0330>-3:30`. An empty one is no rule.
pub fn posix(text: &str) -> Result<Rule, String> {
    if text.is_empty() {
        return Ok(Rule::None);
    }
    let mut p = Posix {
        s: text.as_bytes(),
        at: 0,
    };
    p.name()?;
    // POSIX offsets are west of Greenwich: `JST-9` is UTC+9.
    let std = -p.offset()?;
    if p.done() {
        return Ok(Rule::Fixed(std));
    }
    p.name()?;
    let dst = if p.peek() == Some(b',') {
        std + 3600
    } else {
        -p.offset()?
    };
    p.expect(b',')?;
    let start = p.when()?;
    p.expect(b',')?;
    let end = p.when()?;
    if !p.done() {
        return Err(format!("`{text}` goes on after its rule"));
    }
    Ok(Rule::Dst {
        std,
        dst,
        start,
        end,
    })
}

struct Posix<'a> {
    s: &'a [u8],
    at: usize,
}

impl Posix<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }
    fn done(&self) -> bool {
        self.at == self.s.len()
    }
    fn expect(&mut self, b: u8) -> Result<(), String> {
        if self.peek() == Some(b) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at {}", b as char, self.at))
        }
    }
    fn name(&mut self) -> Result<(), String> {
        if self.peek() == Some(b'<') {
            while let Some(b) = self.peek() {
                self.at += 1;
                if b == b'>' {
                    return Ok(());
                }
            }
            return Err("a name in <> is not closed".into());
        }
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
            self.at += 1;
        }
        if self.at - start < 3 {
            return Err("a zone name of fewer than three letters".into());
        }
        Ok(())
    }
    fn number(&mut self) -> Result<i64, String> {
        let start = self.at;
        let mut n: i64 = 0;
        while let Some(b) = self.peek().filter(u8::is_ascii_digit) {
            n = n * 10 + (b - b'0') as i64;
            self.at += 1;
        }
        if self.at == start {
            return Err(format!("expected a number at {}", self.at));
        }
        Ok(n)
    }
    /// `[+-]hh[:mm[:ss]]`, in seconds.
    fn offset(&mut self) -> Result<i64, String> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.at += 1;
                -1
            }
            Some(b'+') => {
                self.at += 1;
                1
            }
            _ => 1,
        };
        let mut secs = self.number()? * 3600;
        if self.peek() == Some(b':') {
            self.at += 1;
            secs += self.number()? * 60;
            if self.peek() == Some(b':') {
                self.at += 1;
                secs += self.number()?;
            }
        }
        Ok(sign * secs)
    }
    fn when(&mut self) -> Result<When, String> {
        let day = match self.peek() {
            Some(b'M') => {
                self.at += 1;
                let month = self.number()?;
                self.expect(b'.')?;
                let week = self.number()?;
                self.expect(b'.')?;
                let weekday = self.number()?;
                if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                    return Err("a day `Mm.w.d` out of range".into());
                }
                Day::Month {
                    month: month as u8,
                    week: week as u8,
                    weekday: weekday as u8,
                }
            }
            Some(b'J') => {
                self.at += 1;
                let n = self.number()?;
                if !(1..=365).contains(&n) {
                    return Err("a day `Jn` out of range".into());
                }
                Day::Julian(n as u16)
            }
            _ => {
                let n = self.number()?;
                if n > 365 {
                    return Err("a day `n` out of range".into());
                }
                Day::Zero(n as u16)
            }
        };
        let time = if self.peek() == Some(b'/') {
            self.at += 1;
            self.offset()?
        } else {
            7200
        };
        Ok(When { day, time })
    }
}

/// Writes `zones` (name to TZif data) and the database's `version` in
/// Ayu's form. Zones whose data is the same (`Asia/Calcutta` and
/// `Asia/Kolkata`) share it.
pub fn write(version: &str, zones: &BTreeMap<String, Zone>) -> Vec<u8> {
    let mut blobs: Vec<Vec<u8>> = Vec::new();
    let mut names: Vec<(&str, usize)> = Vec::new();
    for (name, zone) in zones {
        let blob = encode(zone);
        let index = match blobs.iter().position(|b| *b == blob) {
            Some(i) => i,
            None => {
                blobs.push(blob);
                blobs.len() - 1
            }
        };
        names.push((name, index));
    }
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(FORM);
    bytes(&mut out, version.as_bytes());
    varint(&mut out, names.len() as u64);
    for (name, index) in &names {
        bytes(&mut out, name.as_bytes());
        varint(&mut out, *index as u64);
    }
    varint(&mut out, blobs.len() as u64);
    for blob in &blobs {
        bytes(&mut out, blob);
    }
    out
}

/// One zone's data.
pub fn encode(z: &Zone) -> Vec<u8> {
    let mut out = Vec::new();
    varint(&mut out, z.types.len() as u64);
    for (utoff, dst) in &z.types {
        signed(&mut out, *utoff);
        out.push(*dst as u8);
    }
    varint(&mut out, z.initial as u64);
    varint(&mut out, z.changes.len() as u64);
    let mut last = 0i64;
    for (at, index) in &z.changes {
        signed(&mut out, at - last);
        last = *at;
        varint(&mut out, *index as u64);
    }
    match &z.rule {
        Rule::None => out.push(0),
        Rule::Fixed(off) => {
            out.push(1);
            signed(&mut out, *off);
        }
        Rule::Dst {
            std,
            dst,
            start,
            end,
        } => {
            out.push(2);
            signed(&mut out, *std);
            signed(&mut out, *dst);
            for w in [start, end] {
                match w.day {
                    Day::Month {
                        month,
                        week,
                        weekday,
                    } => out.extend_from_slice(&[0, month, week, weekday]),
                    Day::Julian(n) => {
                        out.push(1);
                        varint(&mut out, n as u64);
                    }
                    Day::Zero(n) => {
                        out.push(2);
                        varint(&mut out, n as u64);
                    }
                }
                signed(&mut out, w.time);
            }
        }
    }
    out
}

/// What `write` wrote: the version, and each name with its zone.
pub fn read(data: &[u8]) -> Result<(String, Vec<(String, Zone)>), String> {
    let mut r = Bin { data, at: 0 };
    if r.take(4)? != MAGIC || r.u8()? != FORM {
        return Err("not Ayu's time zones, in this form".into());
    }
    let version = String::from_utf8(r.bytes()?.to_vec()).map_err(|_| "a version not text")?;
    let n = r.varint()? as usize;
    let mut names = Vec::with_capacity(n);
    for _ in 0..n {
        let name = String::from_utf8(r.bytes()?.to_vec()).map_err(|_| "a name not text")?;
        names.push((name, r.varint()? as usize));
    }
    let b = r.varint()? as usize;
    let mut zones = Vec::with_capacity(b);
    for _ in 0..b {
        zones.push(decode(r.bytes()?)?);
    }
    if !r.at_end() {
        return Err("bytes after the zones".into());
    }
    let mut out = Vec::with_capacity(n);
    for (name, i) in names {
        let z = zones.get(i).ok_or("a name of no zone")?.clone();
        out.push((name, z));
    }
    Ok((version, out))
}

/// One zone's data, as `encode` wrote it.
pub fn decode(data: &[u8]) -> Result<Zone, String> {
    let mut r = Bin { data, at: 0 };
    let n = r.varint()? as usize;
    let mut types = Vec::with_capacity(n);
    for _ in 0..n {
        types.push((r.signed()?, r.u8()? != 0));
    }
    let initial = r.varint()? as usize;
    let m = r.varint()? as usize;
    let mut changes = Vec::with_capacity(m);
    let mut last = 0i64;
    for _ in 0..m {
        last += r.signed()?;
        changes.push((last, r.varint()? as usize));
    }
    let rule = match r.u8()? {
        0 => Rule::None,
        1 => Rule::Fixed(r.signed()?),
        2 => {
            let std = r.signed()?;
            let dst = r.signed()?;
            let mut whens = Vec::new();
            for _ in 0..2 {
                let day = match r.u8()? {
                    0 => Day::Month {
                        month: r.u8()?,
                        week: r.u8()?,
                        weekday: r.u8()?,
                    },
                    1 => Day::Julian(r.varint()? as u16),
                    2 => Day::Zero(r.varint()? as u16),
                    _ => return Err("a day of no form".into()),
                };
                whens.push(When {
                    day,
                    time: r.signed()?,
                });
            }
            let end = whens.pop().unwrap();
            let start = whens.pop().unwrap();
            Rule::Dst {
                std,
                dst,
                start,
                end,
            }
        }
        _ => return Err("a rule of no form".into()),
    };
    if !r.at_end() {
        return Err("bytes after a zone".into());
    }
    Ok(Zone {
        types,
        initial,
        changes,
        rule,
    })
}

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// A signed number, zigzag: 0, -1, 1, -2, ... as 0, 1, 2, 3, ...
fn signed(out: &mut Vec<u8>, n: i64) {
    varint(out, ((n << 1) ^ (n >> 63)) as u64);
}

fn bytes(out: &mut Vec<u8>, b: &[u8]) {
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

struct Bin<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bin<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or("too long")?;
        let s = self.data.get(self.at..end).ok_or("the data ends early")?;
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn varint(&mut self) -> Result<u64, String> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            n |= ((b & 0x7f) as u64) << shift;
            if b < 0x80 {
                return Ok(n);
            }
        }
        Err("a number too long".into())
    }
    fn signed(&mut self) -> Result<i64, String> {
        let n = self.varint()?;
        Ok(((n >> 1) as i64) ^ -((n & 1) as i64))
    }
    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.varint()? as usize;
        self.take(n)
    }
    fn at_end(&self) -> bool {
        self.at == self.data.len()
    }
}

/// Every zone of `jiff-tzdb`, read from its TZif data, by name.
pub fn bundled() -> Result<BTreeMap<String, Zone>, String> {
    let mut zones = BTreeMap::new();
    for name in jiff_tzdb::available() {
        let (canonical, data) = jiff_tzdb::get(name).ok_or("a listed zone is missing")?;
        let zone = read_tzif(data).map_err(|e| format!("{canonical}: {e}"))?;
        zones.insert(canonical.to_string(), zone);
    }
    Ok(zones)
}

/// The version of the database `bundled` reads.
pub fn version() -> &'static str {
    jiff_tzdb::VERSION
}

/// What `src/tzdata/zones.bin` holds, made anew.
pub fn generate() -> Result<Vec<u8>, String> {
    Ok(write(version(), &bundled()?))
}

impl Zone {
    /// The zone's offset from UTC at `t` (Unix seconds), in seconds: what
    /// a reader of this data computes, here to be checked against another
    /// implementation.
    pub fn offset_at(&self, t: i64) -> i64 {
        // The last change at or before `t`.
        let i = self.changes.partition_point(|(at, _)| *at <= t);
        if i == 0 {
            return self.types[self.initial].0;
        }
        if i < self.changes.len() {
            return self.types[self.changes[i - 1].1].0;
        }
        let last = self.types[self.changes[i - 1].1].0;
        match &self.rule {
            Rule::None => last,
            Rule::Fixed(off) => *off,
            Rule::Dst {
                std,
                dst,
                start,
                end,
            } => {
                let year = civil_year(t + std);
                // DST is on from `start` (read in standard time) to `end`
                // (read in daylight time), in the year of `t`; in the
                // southern hemisphere `end` comes first in the year.
                let on = |y: i64| -> (i64, i64) {
                    (
                        day_start(y, &start.day) + start.time - std,
                        day_start(y, &end.day) + end.time - dst,
                    )
                };
                for y in [year - 1, year, year + 1] {
                    let (s, e) = on(y);
                    if s < e {
                        if s <= t && t < e {
                            return *dst;
                        }
                    } else {
                        // From `s` in year `y` to `e` in year `y + 1`.
                        let (_, e2) = on(y + 1);
                        if s <= t && t < e2 {
                            return *dst;
                        }
                    }
                }
                *std
            }
        }
    }
}

/// Days from 1970-01-01 to `y`-`m`-`d`, proleptic Gregorian (Howard
/// Hinnant's `days_from_civil`).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_year(t: i64) -> i64 {
    let z = t.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + if m <= 2 { 1 } else { 0 }
}

fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

/// The first second (local, as Unix seconds of that wall clock) of the day
/// `day` names in year `y`.
fn day_start(y: i64, day: &Day) -> i64 {
    let days = match *day {
        Day::Month {
            month,
            week,
            weekday,
        } => {
            let m = month as i64;
            let first = days_from_civil(y, m, 1);
            // 1970-01-01 was a Thursday (4).
            let first_wd = (first + 4).rem_euclid(7);
            let mut d = first + (weekday as i64 - first_wd).rem_euclid(7) + (week as i64 - 1) * 7;
            let next = if m == 12 {
                days_from_civil(y + 1, 1, 1)
            } else {
                days_from_civil(y, m + 1, 1)
            };
            while d >= next {
                d -= 7;
            }
            d
        }
        Day::Julian(n) => {
            let n = n as i64;
            let jan1 = days_from_civil(y, 1, 1);
            // February 29 is never counted.
            if is_leap(y) && n >= 60 {
                jan1 + n
            } else {
                jan1 + n - 1
            }
        }
        Day::Zero(n) => days_from_civil(y, 1, 1) + n as i64,
    };
    days * 86400
}
