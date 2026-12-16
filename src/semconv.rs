//! The names of OpenTelemetry's semantic conventions that Ayu writes, and
//! the versions of the conventions it writes them for (SPEC §12.7,
//! "Following OpenTelemetry's versions"; §13.8).
//!
//! Every attribute name an export carries comes from [`Name::keys`]; a test
//! fails on one written anywhere else, so a name cannot change by accident.
//! A program names the version it writes in `ayu.toml`
//! (`[standards] otel = "1.45"`), which the build puts in the module as the
//! section [`SECTION`], so what an exporting program sends is decided when
//! it is built.

use std::path::Path;

/// The custom section that carries the program's versions to the runner.
pub const SECTION: &str = "ayu:standards";

/// A version of the semantic conventions that Ayu writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    /// What Ayu wrote before it named a version: `code.function`,
    /// `code.filepath`, `code.lineno` and `thread.id`.
    V1_26,
    /// The `code.*` names that 1.33 made stable; `thread.id`, still in
    /// development, is not written.
    V1_45,
}

/// Every version Ayu writes, oldest first.
pub const VERSIONS: [Version; 2] = [Version::V1_26, Version::V1_45];

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        VERSIONS.into_iter().find(|v| v.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Version::V1_26 => "1.26",
            Version::V1_45 => "1.45",
        }
    }

    /// The URL OTLP's `schemaUrl` names the version by.
    pub fn schema_url(self) -> String {
        format!("https://opentelemetry.io/schemas/{}.0", self.as_str())
    }

    pub fn oldest() -> Version {
        VERSIONS[0]
    }

    pub fn newest() -> Version {
        VERSIONS[VERSIONS.len() - 1]
    }
}

/// How settled a name is in the conventions: a stable one is not renamed
/// before their 2.0, and one in development may change in any release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stability {
    Stable,
    Development,
}

/// An attribute Ayu writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    ServiceName,
    CodeFunction,
    CodeFile,
    CodeLine,
    ThreadId,
    HttpRequestMethod,
    HttpResponseStatusCode,
    ServerAddress,
    ServerPort,
    UrlScheme,
    ErrorType,
    TestSuiteName,
    TestSuiteRunStatus,
    TestCaseName,
    TestCaseResultStatus,
    BenchName,
}

/// Every name, for the tests and the audit.
pub const NAMES: [Name; 16] = [
    Name::ServiceName,
    Name::CodeFunction,
    Name::CodeFile,
    Name::CodeLine,
    Name::ThreadId,
    Name::HttpRequestMethod,
    Name::HttpResponseStatusCode,
    Name::ServerAddress,
    Name::ServerPort,
    Name::UrlScheme,
    Name::ErrorType,
    Name::TestSuiteName,
    Name::TestSuiteRunStatus,
    Name::TestCaseName,
    Name::TestCaseResultStatus,
    Name::BenchName,
];

impl Name {
    /// The key in `version`, or `None` where that version does not have it
    /// written: a name still in development is written only by 1.26, which
    /// is what Ayu wrote before it named versions.
    pub fn key(self, version: Version) -> Option<&'static str> {
        use Name::*;
        use Version::*;
        Some(match (self, version) {
            (ServiceName, _) => "service.name",
            (CodeFunction, V1_26) => "code.function",
            (CodeFunction, V1_45) => "code.function.name",
            (CodeFile, V1_26) => "code.filepath",
            (CodeFile, V1_45) => "code.file.path",
            (CodeLine, V1_26) => "code.lineno",
            (CodeLine, V1_45) => "code.line.number",
            (ThreadId, V1_26) => "thread.id",
            (ThreadId, V1_45) => return None,
            (HttpRequestMethod, _) => "http.request.method",
            (HttpResponseStatusCode, _) => "http.response.status_code",
            (ServerAddress, _) => "server.address",
            (ServerPort, _) => "server.port",
            (UrlScheme, _) => "url.scheme",
            (ErrorType, _) => "error.type",
            // Ayu's own (SPEC §12.7): what the conventions do not name.
            (BenchName, _) => "ayu.bench.name",
            (TestSuiteName | TestSuiteRunStatus | TestCaseName | TestCaseResultStatus, _) => {
                return None;
            }
        })
    }

    /// The key of a name still in development, which a version leaves out
    /// unless `otel-development` is on.
    pub fn development_key(self) -> Option<&'static str> {
        match self {
            Name::ThreadId => Some("thread.id"),
            Name::TestSuiteName => Some("test.suite.name"),
            Name::TestSuiteRunStatus => Some("test.suite.run.status"),
            Name::TestCaseName => Some("test.case.name"),
            Name::TestCaseResultStatus => Some("test.case.result.status"),
            _ => None,
        }
    }

    /// How settled the name is in the newest version Ayu writes.
    pub fn stability(self) -> Stability {
        match self {
            Name::ThreadId
            | Name::TestSuiteName
            | Name::TestSuiteRunStatus
            | Name::TestCaseName
            | Name::TestCaseResultStatus => Stability::Development,
            _ => Stability::Stable,
        }
    }
}

/// What a program writes: a version, and while dashboards move from an
/// older one, that one's names too (`otel = { version = "1.45", also =
/// "1.26" }`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Otel {
    pub version: Version,
    pub also: Option<Version>,
    /// `[experimental] features = ["otel-development"]` (SPEC §13.9): the
    /// names still in development are written under `version` too, by the
    /// key they had last.
    pub development: bool,
}

impl Default for Otel {
    /// A module that does not say (one built before versions were named,
    /// or by hand) writes what Ayu wrote then.
    fn default() -> Self {
        Otel {
            version: Version::oldest(),
            also: None,
            development: false,
        }
    }
}

impl Otel {
    /// The keys `name` is written under: the version's, then the older
    /// one's where it differs.
    pub fn keys(self, name: Name) -> Vec<&'static str> {
        let mut keys: Vec<&'static str> = name
            .key(self.version)
            .or_else(|| self.development.then(|| name.development_key()).flatten())
            .into_iter()
            .collect();
        if let Some(old) = self.also.and_then(|v| name.key(v))
            && !keys.contains(&old)
        {
            keys.push(old);
        }
        keys
    }

    /// The text of [`SECTION`].
    pub fn encode(self) -> String {
        let mut text = format!("otel {}\n", self.version.as_str());
        if let Some(also) = self.also {
            text += &format!("otel-also {}\n", also.as_str());
        }
        if self.development {
            text += "otel-development\n";
        }
        text
    }

    pub fn decode(text: &str) -> Result<Otel, String> {
        let mut otel = Otel::default();
        for line in text.lines().filter(|l| !l.is_empty()) {
            if line == "otel-development" {
                otel.development = true;
                continue;
            }
            let (key, value) = line
                .split_once(' ')
                .ok_or_else(|| format!("a line of {SECTION} without a value: {line:?}"))?;
            let version = Version::parse(value).ok_or_else(|| {
                format!("{SECTION} names OpenTelemetry {value}, which this runner does not write; use a runner built from the same Ayu")
            })?;
            match key {
                "otel" => otel.version = version,
                "otel-also" => otel.also = Some(version),
                _ => {
                    return Err(format!(
                        "{SECTION} has a line this runner does not know: {line:?}"
                    ));
                }
            }
        }
        Ok(otel)
    }

    /// What the module `wasm` writes: its section, or what Ayu wrote before
    /// versions were named.
    pub fn of_module(wasm: &[u8]) -> Result<Otel, String> {
        match crate::peers::section_text(wasm, SECTION)
            .map_err(|()| format!("the module's {SECTION} is not text"))?
        {
            Some(text) => Otel::decode(&text),
            None => Ok(Otel::default()),
        }
    }
}

/// The versions of the project `program` belongs to, and a warning when its
/// manifest does not say (SPEC §13.8): no manifest is the newest version,
/// and a manifest without `otel` the oldest.
pub fn of_program(program: &Path) -> Result<(Otel, Option<String>), String> {
    match crate::peers::manifest_of(program) {
        Some(toml) => {
            let (mut otel, warning) =
                read(&toml).map_err(|e| format!("ayu.toml: [standards]: {e}"))?;
            otel.development = crate::experimental::declared(&toml)
                .map_err(|e| format!("ayu.toml: {e}"))?
                .iter()
                .any(|n| n == crate::experimental::OTEL_DEVELOPMENT);
            Ok((otel, warning))
        }
        None => Ok((
            Otel {
                version: Version::newest(),
                also: None,
                development: false,
            },
            None,
        )),
    }
}

/// The `otel` of an `ayu.toml`'s `[standards]`, or the oldest version with
/// a warning.
pub fn read(toml: &str) -> Result<(Otel, Option<String>), String> {
    let mut in_table = false;
    for line in toml.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_table = line == "[standards]";
            continue;
        }
        if !in_table {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "otel" {
            return Err(format!(
                "'{}' is not a standard Ayu writes a version of; it knows otel",
                key.trim()
            ));
        }
        return parse_otel(value.trim()).map(|o| (o, None));
    }
    Ok((
        Otel::default(),
        Some(format!(
            "says no version of OpenTelemetry's conventions, so a trace it exports uses {}'s names; add `otel = \"{}\"` under [standards]",
            Version::oldest().as_str(),
            Version::newest().as_str()
        )),
    ))
}

/// `"1.45"`, or `{ version = "1.45", also = "1.26" }`.
fn parse_otel(value: &str) -> Result<Otel, String> {
    let version = |text: &str| -> Result<Version, String> {
        let text = text.trim();
        let unquoted = text
            .strip_prefix('"')
            .and_then(|t| t.strip_suffix('"'))
            .ok_or_else(|| format!("otel: expected a version in quotes, found {text}"))?;
        Version::parse(unquoted).ok_or_else(|| {
            let known: Vec<&str> = VERSIONS.iter().map(|v| v.as_str()).collect();
            format!(
                "otel: this ayu does not write version {unquoted} of OpenTelemetry's conventions; it writes {}",
                known.join(" and ")
            )
        })
    };
    let Some(inner) = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')) else {
        return Ok(Otel {
            version: version(value)?,
            also: None,
            development: false,
        });
    };
    let mut otel: Option<Version> = None;
    let mut also = None;
    for part in inner.split(',').filter(|p| !p.trim().is_empty()) {
        let (key, v) = part
            .split_once('=')
            .ok_or_else(|| format!("otel: expected `key = value`, found {}", part.trim()))?;
        match key.trim() {
            "version" => otel = Some(version(v)?),
            "also" => also = Some(version(v)?),
            other => {
                return Err(format!(
                    "otel: '{other}' is not a key; it takes version and also"
                ));
            }
        }
    }
    let version = otel.ok_or("otel: a table needs `version`")?;
    if also.is_some_and(|a| a >= version) {
        return Err(
            "otel: `also` is the older version, written beside `version` while dashboards move"
                .into(),
        );
    }
    Ok(Otel {
        version,
        also,
        development: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_names_its_version() {
        let (o, w) = read("[package]\nname = \"x\"\n\n[standards]\notel = \"1.45\"\n").unwrap();
        assert_eq!((o.version, o.also, w), (Version::V1_45, None, None));
        let (o, _) = read("[standards]\notel = { version = \"1.45\", also = \"1.26\" }\n").unwrap();
        assert_eq!(o.also, Some(Version::V1_26));
        assert_eq!(o.keys(Name::CodeFile), ["code.file.path", "code.filepath"]);
        assert_eq!(o.keys(Name::ThreadId), ["thread.id"]);
        assert_eq!(o.keys(Name::ServiceName), ["service.name"]);
    }

    #[test]
    fn what_does_not_say_is_the_oldest_with_a_warning() {
        let (o, w) = read("[package]\nname = \"x\"\n").unwrap();
        assert_eq!(o.version, Version::V1_26);
        assert!(
            w.unwrap()
                .contains("add `otel = \"1.45\"` under [standards]")
        );
    }

    #[test]
    fn a_version_it_does_not_write_is_an_error() {
        let e = read("[standards]\notel = \"1.9\"\n").unwrap_err();
        assert!(e.contains("it writes 1.26 and 1.45"), "{e}");
        let e = read("[standards]\nopenapi = \"3.1\"\n").unwrap_err();
        assert!(e.contains("'openapi' is not a standard"), "{e}");
        let e = read("[standards]\notel = { version = \"1.26\", also = \"1.45\" }\n").unwrap_err();
        assert!(e.contains("`also` is the older version"), "{e}");
    }

    #[test]
    fn the_section_round_trips() {
        let o = Otel {
            version: Version::V1_45,
            also: Some(Version::V1_26),
            development: false,
        };
        assert_eq!(Otel::decode(&o.encode()), Ok(o));
        let dev = Otel {
            development: true,
            ..o
        };
        assert_eq!(Otel::decode(&dev.encode()), Ok(dev));
        assert_eq!(dev.keys(Name::ThreadId), ["thread.id"]);
        let dev = Otel { also: None, ..dev };
        assert_eq!(dev.keys(Name::ThreadId), ["thread.id"]);
        assert_eq!(
            Otel {
                development: false,
                ..dev
            }
            .keys(Name::ThreadId),
            Vec::<&str>::new()
        );
    }

    /// Every name Ayu writes is in development only where the table says,
    /// and the newest version writes none of those.
    #[test]
    fn the_newest_version_writes_stable_names_only() {
        for n in NAMES {
            if n.stability() == Stability::Development {
                assert_eq!(n.key(Version::newest()), None, "{n:?}");
            } else {
                assert!(n.key(Version::newest()).is_some(), "{n:?}");
            }
        }
    }
}
