//! Structured logs (SPEC §12.7): the lines `log_info(t"...")` and the other
//! levels write.
//!
//! The prelude makes a message's template, its text and its attributes (the
//! members of a JSON object); the host adds the time, the level, the trace's
//! ids and the service, and writes one JSON object per line, or a line for
//! people with `AYU_LOG_FORMAT=text`.

use crate::json::quote;
use std::sync::OnceLock;

/// The levels, by the number the prelude passes.
pub const LEVELS: [&str; 4] = ["debug", "info", "warn", "error"];

/// How lines are written: from `AYU_LOG_LEVEL`, `AYU_LOG_FORMAT` and
/// `OTEL_SERVICE_NAME`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Lines below this level are not written.
    pub min_level: i64,
    pub text: bool,
    pub service: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            min_level: 1,
            text: false,
            service: None,
        }
    }
}

impl Config {
    /// The configuration from the environment, read once.
    pub fn from_env() -> Config {
        static CONFIG: OnceLock<Config> = OnceLock::new();
        CONFIG
            .get_or_init(|| {
                let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
                Config {
                    min_level: var("AYU_LOG_LEVEL").map_or(1, |v| parse_level(&v)),
                    text: var("AYU_LOG_FORMAT").is_some_and(|v| v.eq_ignore_ascii_case("text")),
                    service: var("OTEL_SERVICE_NAME"),
                }
            })
            .clone()
    }
}

/// A level's number from its name; an unknown one is info.
pub fn parse_level(name: &str) -> i64 {
    match name.to_ascii_lowercase().as_str() {
        "debug" | "trace" => 0,
        "warn" | "warning" => 2,
        "error" => 3,
        _ => 1,
    }
}

/// One call of a log function.
pub struct Record<'a> {
    pub level: i64,
    pub template: &'a str,
    pub msg: &'a str,
    /// The attributes: members of a JSON object, without the braces.
    pub attrs: &'a str,
    /// The trace id and the id of the span open, when the run is traced.
    pub ids: Option<(String, String)>,
}

impl Record<'_> {
    /// The line to write at `now_ms` (Unix time), without its line break, or
    /// `None` below the minimum level.
    pub fn line(&self, config: &Config, now_ms: i64) -> Option<String> {
        if self.level < config.min_level {
            return None;
        }
        let level = LEVELS[self.level.clamp(0, 3) as usize];
        let time = rfc3339(now_ms);
        if config.text {
            let mut out = format!("{time} {:<5} {}", level.to_uppercase(), self.msg);
            if let Some((trace, span)) = &self.ids {
                out.push_str(&format!(" trace_id={trace} span_id={span}"));
            }
            return Some(out);
        }
        let mut out = format!(
            "{{\"time\":\"{time}\",\"level\":\"{level}\",\"msg\":{},\"template\":{}",
            quote(self.msg),
            quote(self.template)
        );
        if let Some(service) = &config.service {
            out.push_str(&format!(",\"service\":{}", quote(service)));
        }
        if let Some((trace, span)) = &self.ids {
            out.push_str(&format!(",\"trace_id\":\"{trace}\",\"span_id\":\"{span}\""));
        }
        if !self.attrs.is_empty() {
            out.push(',');
            out.push_str(self.attrs);
        }
        out.push('}');
        Some(out)
    }
}

/// The wall clock, in milliseconds since 1970.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// `ms` (Unix time) as RFC 3339 in UTC, to the millisecond:
/// `2026-12-06T09:30:00.123Z`.
pub fn rfc3339(ms: i64) -> String {
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_rfc3339() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339(951_782_400_123), "2000-02-29T00:00:00.123Z");
        assert_eq!(rfc3339(1_796_546_595_007), "2026-12-06T08:43:15.007Z");
    }

    #[test]
    fn lines() {
        let r = Record {
            level: 2,
            template: "user {id} is {state}",
            msg: "user 7 is \"away\"",
            attrs: "\"id\":7,\"state\":\"away\"",
            ids: Some(("t".repeat(32), "s".repeat(16))),
        };
        let config = Config {
            service: Some("shop".into()),
            ..Config::default()
        };
        assert_eq!(
            r.line(&config, 0).unwrap(),
            format!(
                r#"{{"time":"1970-01-01T00:00:00.000Z","level":"warn","msg":"user 7 is \"away\"","template":"user {{id}} is {{state}}","service":"shop","trace_id":"{}","span_id":"{}","id":7,"state":"away"}}"#,
                "t".repeat(32),
                "s".repeat(16)
            )
        );
        let text = Config {
            text: true,
            ..Config::default()
        };
        assert_eq!(
            r.line(&text, 0).unwrap(),
            format!(
                "1970-01-01T00:00:00.000Z WARN  user 7 is \"away\" trace_id={} span_id={}",
                "t".repeat(32),
                "s".repeat(16)
            )
        );
        let quiet = Config {
            min_level: 3,
            ..Config::default()
        };
        assert_eq!(r.line(&quiet, 0), None);
    }
}
