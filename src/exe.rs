//! `ayu build --exe`: a program as one executable file.
//!
//! The executable is a copy of a runner with the program appended (its
//! payload), then a trailer. At start, the runner looks at its own end: if a
//! trailer is there, it runs the program it carries instead of reading a
//! command line.
//!
//! ```text
//! [runner] [payload] [SHA-256 of the payload: 32] [payload length: u64 LE]
//!          [kind: u8] [flags: u8] [0: 6 bytes] [MAGIC]
//! ```
//!
//! Bit 0 of the flags is the mode the program runs in unless `AYU_MODE`
//! says otherwise: 1 for debug, 0 for release (SPEC §12.12). A runner from
//! before the flags reads the byte as one of the zeros, and runs it in
//! release mode.
//!
//! The payload is of one of two kinds ([`Kind`]):
//!
//! - **Precompiled**: machine code Cranelift compiled ahead of time for the
//!   runner's target ([`Precompiled`]): for a module with threads, both for
//!   greent, which runs its tasks as green threads, and for OS threads.
//!   `ayu-runner`, which has no compiler, runs only this kind; it starts
//!   without compiling anything.
//! - **Wasm**: the module itself, compiled when the executable starts. Only a
//!   runner with a compiler (a whole `ayu`) runs it.
//!
//! Executables of the first format, [`MAGIC_V1`], end `[module] [length: u64
//! LE] [MAGIC_V1]` and carry a module; `ayu` still runs them, and writes them
//! for a runner from before this format (one that says nothing about itself,
//! see [`RunnerInfo`]).
//!
//! The runner is not changed, so any runner built for the target serves: one
//! built for Linux makes Linux executables.

/// Ends an executable that carries a program.
pub const MAGIC: &[u8; 8] = b"AYUEXE02";

/// Ended an executable of the first format, which carried a module.
pub const MAGIC_V1: &[u8; 8] = b"AYUEXE01";

/// The bytes after the payload: its hash, length, kind and the magic.
pub const TRAILER: usize = 32 + 8 + 8 + 8;

/// What an executable's payload is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Wasm module, compiled when the executable starts.
    Wasm = 1,
    /// Code compiled ahead of time: see [`Precompiled`].
    Precompiled = 2,
}

impl Kind {
    fn from_byte(b: u8) -> Option<Kind> {
        match b {
            1 => Some(Kind::Wasm),
            2 => Some(Kind::Precompiled),
            _ => None,
        }
    }
}

/// The runner with `payload` appended, to run in debug mode by default if
/// `debug`. A runner that already carries a program is used without it.
pub fn pack(runner: &[u8], kind: Kind, payload: &[u8], debug: bool) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let base = base(runner);
    let mut out = Vec::with_capacity(base.len() + payload.len() + TRAILER);
    out.extend_from_slice(base);
    out.extend_from_slice(payload);
    out.extend_from_slice(&Sha256::digest(payload));
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.push(kind as u8);
    out.push(u8::from(debug));
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(MAGIC);
    out
}

/// The runner with `wasm` appended in the first format, for a runner from
/// before this one.
pub fn pack_v1(runner: &[u8], wasm: &[u8]) -> Vec<u8> {
    let base = base(runner);
    let mut out = Vec::with_capacity(base.len() + wasm.len() + 16);
    out.extend_from_slice(base);
    out.extend_from_slice(wasm);
    out.extend_from_slice(&(wasm.len() as u64).to_le_bytes());
    out.extend_from_slice(MAGIC_V1);
    out
}

/// The runner without the program it carries, if it carries one.
pub fn base(exe: &[u8]) -> &[u8] {
    match locate(exe) {
        Ok(Some(found)) => &exe[..found.start],
        // Damaged: keep what is certainly the runner's.
        _ => exe,
    }
}

/// Where an executable's payload is, read from its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    /// Where the payload starts and how long it is.
    pub start: usize,
    pub len: usize,
    /// The SHA-256 the trailer records (none in the first format).
    pub hash: Option<[u8; 32]>,
    /// It runs in debug mode unless `AYU_MODE` says otherwise.
    pub debug: bool,
}

/// Reads the trailer at the end of `tail`, the last bytes of a file of `size`
/// bytes (at least [`TRAILER`] of them, or the whole file). `Ok(None)` if the
/// file carries no program; an error if its trailer is damaged.
pub fn trailer(tail: &[u8], size: u64) -> Result<Option<Found>, String> {
    let n = tail.len();
    if n < 16 {
        return Ok(None);
    }
    let damaged = || "the program this executable carries is damaged (its trailer)".to_string();
    let position = |len: u64, after: usize| -> Result<(usize, usize), String> {
        let len = usize::try_from(len).map_err(|_| damaged())?;
        let end = usize::try_from(size).map_err(|_| damaged())?;
        let start = end
            .checked_sub(after)
            .and_then(|e| e.checked_sub(len))
            .ok_or_else(damaged)?;
        Ok((start, len))
    };
    let magic = &tail[n - 8..];
    if magic == MAGIC_V1 {
        let len = u64::from_le_bytes(tail[n - 16..n - 8].try_into().unwrap());
        let (start, len) = position(len, 16)?;
        return Ok(Some(Found {
            kind: Kind::Wasm,
            start,
            len,
            hash: None,
            debug: false,
        }));
    }
    if magic != MAGIC {
        return Ok(None);
    }
    if n < TRAILER {
        return Err(damaged());
    }
    let t = &tail[n - TRAILER..];
    let kind = Kind::from_byte(t[40]).ok_or_else(|| {
        format!(
            "the program this executable carries is of a kind (#{}) this runner does not know; \
             a newer ayu made it",
            t[40]
        )
    })?;
    let len = u64::from_le_bytes(t[32..40].try_into().unwrap());
    let (start, len) = position(len, TRAILER)?;
    Ok(Some(Found {
        kind,
        start,
        len,
        hash: Some(t[..32].try_into().unwrap()),
        debug: t[41] & 1 == 1,
    }))
}

/// [`trailer`] for an executable read whole.
pub fn locate(exe: &[u8]) -> Result<Option<Found>, String> {
    let tail = &exe[exe.len().saturating_sub(TRAILER)..];
    trailer(tail, exe.len() as u64)
}

/// Checks a payload against the hash its trailer records.
pub fn verify(found: &Found, payload: &[u8]) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    match found.hash {
        Some(h) if Sha256::digest(payload)[..] != h => Err(
            "the program this executable carries is damaged: its checksum does not match; \
             build the executable again"
                .into(),
        ),
        _ => Ok(()),
    }
}

/// The payload an executable carries, checked: its kind and bytes.
pub fn unpack(exe: &[u8]) -> Result<Option<(Kind, &[u8])>, String> {
    let Some(found) = locate(exe)? else {
        return Ok(None);
    };
    let payload = &exe[found.start..found.start + found.len];
    verify(&found, payload)?;
    Ok(Some((found.kind, payload)))
}

/// A payload of code compiled ahead of time:
///
/// ```text
/// [flags: u32 LE] [sites length: u32 LE] [sites]
///     [greent length: u64 LE] [greent]    (with flag 2 only)
///     [greent sites length: u32 LE] [greent sites]    (with flag 32 only)
///     [code]
/// ```
///
/// Flag 1 is a module with threads, whose engine has other settings
/// (`runtime::engine_config`). `sites` is a Wasm module holding only the
/// custom sections a failure is explained with (`ayu:sites`), since the code
/// is not a module the runner can read them from. `code` is Wasmtime's, for
/// a run on OS threads.
///
/// Flag 2 adds `greent`: the module compiled by greent (SPEC §8.4), which
/// runs its tasks as green threads. A module with threads that greent runs
/// has it; the runner runs it unless `AYU_RUNTIME=threads`, or the run
/// traces, and runs `code` then. A runner from before flag 2 refuses such a
/// payload as one a newer `ayu` made.
///
/// Flag 4 says the program has `[net]` (SPEC §16, "Where the network
/// goes"): `sites` holds its peers, the custom section `ayu:net` with the
/// module's other `ayu:` sections, and the runner holds the program to
/// them. A runner from before flag 4, which would run the program without
/// its limits, refuses the payload as one a newer `ayu` made; a payload
/// with the flag whose `sites` has no peers it can read is damaged.
///
/// Flag 8 says the same of `[fs]` (SPEC §12.5): `sites` holds its
/// directories, the custom section `ayu:fs`. A runner from before flag 8
/// refuses the payload, and one with the flag and no directories it can
/// read is damaged.
///
/// Flag 16 says that dependencies have lists of their own in `[net]` or
/// `[fs]` (SPEC §13.2), each module's call held to its own: `sites` holds
/// them in `ayu:net` and `ayu:fs`, after a line `module <path>`, and which
/// function is whose in `ayu:owners`. A runner from before flag 16, which
/// would hold every call to the program's lists, refuses the payload; one
/// with the flag and no owners it can read is damaged.
///
/// Flag 32 says that `greent` was compiled from another build of the
/// program than `code`: the one without trace points, which a run on
/// greent never uses (a run that traces goes to `code`) and which cost a
/// call-heavy program a quarter of its time. That module numbers its sites
/// and its functions differently, so `greent sites` holds its own custom
/// sections, with the lists flags 4, 8 and 16 speak of, and a run on
/// greent reads those. A runner from before flag 32, which would explain
/// a failure with the other module's sites, refuses the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Precompiled<'a> {
    pub threaded: bool,
    pub sites: &'a [u8],
    /// The code greent compiled, for a run on greent.
    pub greent: Option<&'a [u8]>,
    /// The custom sections of the module `greent` was compiled from, when
    /// it is not the one `code` was: what `sites` is for `code`.
    pub greent_sites: Option<&'a [u8]>,
    pub code: &'a [u8],
    /// `sites` carries the program's `[net]`.
    pub net: bool,
    /// `sites` carries the program's `[fs]`.
    pub fs: bool,
    /// `sites` carries modules' own lists and the owners of the functions.
    pub modules: bool,
}

const THREADED: u32 = 1;
const GREENT: u32 = 2;
const NET: u32 = 4;
const FS: u32 = 8;
const MODULES: u32 = 16;
const GREENT_SITES: u32 = 32;

impl<'a> Precompiled<'a> {
    pub fn encode(&self) -> Vec<u8> {
        let mut flags = if self.threaded { THREADED } else { 0 };
        if self.greent.is_some() {
            flags |= GREENT;
        }
        if self.net {
            flags |= NET;
        }
        if self.fs {
            flags |= FS;
        }
        if self.modules {
            flags |= MODULES;
        }
        if self.greent.is_some() && self.greent_sites.is_some() {
            flags |= GREENT_SITES;
        }
        let greent =
            self.greent.map_or(0, |g| 8 + g.len()) + self.greent_sites.map_or(0, |s| 4 + s.len());
        let mut out = Vec::with_capacity(8 + self.sites.len() + greent + self.code.len());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&(self.sites.len() as u32).to_le_bytes());
        out.extend_from_slice(self.sites);
        if let Some(g) = self.greent {
            out.extend_from_slice(&(g.len() as u64).to_le_bytes());
            out.extend_from_slice(g);
            if let Some(s) = self.greent_sites {
                out.extend_from_slice(&(s.len() as u32).to_le_bytes());
                out.extend_from_slice(s);
            }
        }
        out.extend_from_slice(self.code);
        out
    }

    pub fn decode(payload: &'a [u8]) -> Result<Precompiled<'a>, String> {
        let damaged = || "the precompiled program is damaged".to_string();
        let word = |at: usize| -> Result<u32, String> {
            Ok(u32::from_le_bytes(
                payload
                    .get(at..at + 4)
                    .ok_or_else(damaged)?
                    .try_into()
                    .unwrap(),
            ))
        };
        let flags = word(0)?;
        if flags & !(THREADED | GREENT | NET | FS | MODULES | GREENT_SITES) != 0 {
            return Err(
                "the precompiled program needs settings this runner does not know; \
                 a newer ayu made it"
                    .into(),
            );
        }
        let sites_len = word(4)? as usize;
        let sites = payload.get(8..8 + sites_len).ok_or_else(damaged)?;
        let net = flags & NET != 0;
        let fs = flags & FS != 0;
        let modules = flags & MODULES != 0;
        // The lists the flags speak of are in the sites of each module.
        let listed = |sites: &[u8]| -> Result<(), String> {
            if net && !matches!(crate::peers::in_module(sites), Ok(Some(_))) {
                return Err(damaged());
            }
            if fs && !matches!(crate::dirs::in_module(sites), Ok(Some(_))) {
                return Err(damaged());
            }
            if modules && !matches!(crate::owners::Owners::in_module(sites), Ok(Some(_))) {
                return Err(damaged());
            }
            Ok(())
        };
        listed(sites)?;
        let mut at = 8 + sites_len;
        let greent = if flags & GREENT != 0 {
            let len = payload.get(at..at + 8).ok_or_else(damaged)?;
            let len = usize::try_from(u64::from_le_bytes(len.try_into().unwrap()))
                .map_err(|_| damaged())?;
            let start = at + 8;
            let end = start.checked_add(len).ok_or_else(damaged)?;
            let code = payload.get(start..end).ok_or_else(damaged)?;
            at = end;
            Some(code)
        } else {
            None
        };
        let greent_sites = if flags & GREENT_SITES != 0 {
            // Sites of code that is not there.
            if greent.is_none() {
                return Err(damaged());
            }
            let len = word(at)? as usize;
            let start = at + 4;
            let end = start.checked_add(len).ok_or_else(damaged)?;
            let sites = payload.get(start..end).ok_or_else(damaged)?;
            listed(sites)?;
            at = end;
            Some(sites)
        } else {
            None
        };
        Ok(Precompiled {
            threaded: flags & THREADED != 0,
            sites,
            greent,
            greent_sites,
            code: &payload[at..],
            net,
            fs,
            modules,
        })
    }
}

/// A Wasm module of `wasm`'s `ayu:` custom sections alone (the sites a
/// failure is explained with): what a precompiled payload keeps of the module.
/// With owners (`ayu:owners`), its name section too, which the runner checks
/// them against (`crate::owners::Owners::in_module`).
pub fn custom_sections(wasm: &[u8]) -> Vec<u8> {
    let owned = matches!(
        crate::peers::section_text(wasm, crate::owners::SECTION),
        Ok(Some(_))
    );
    let mut module = wasm_encoder::Module::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CustomSection(c)) = payload
            && (c.name().starts_with("ayu:") || owned && c.name() == "name")
        {
            module.section(&wasm_encoder::CustomSection {
                name: c.name().into(),
                data: c.data().into(),
            });
        }
    }
    module.finish()
}

/// What a runner says about itself, written into its binary as
/// [`RUNNER_INFO`], so that `ayu build --exe` reads it from the file without
/// running it (a runner for another platform does not run here).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerInfo {
    /// The version of Ayu it was built from.
    pub version: String,
    /// Its target triple, which code compiled for it must be for.
    pub target: String,
    /// The Wasmtime version it runs code with. Only this version loads the
    /// code another one compiled.
    pub wasmtime: String,
    /// It can compile a Wasm module itself (a whole `ayu`).
    pub jit: bool,
    /// It holds a program to its `[net]` (SPEC §16, "Where the network
    /// goes"). A runner from before that does not say so, and would run
    /// the program without its limits.
    pub net: bool,
    /// It holds a program to its `[fs]` (SPEC §12.5), as `net` says of
    /// `[net]`.
    pub fs: bool,
    /// It holds each module's calls to the module's own lists (SPEC
    /// §13.2). A runner from before that would hold them to the program's.
    pub modules: bool,
    /// It reads the sites of the module greent's code was compiled from,
    /// where that is another build than the other code's
    /// ([`Precompiled::greent_sites`]).
    pub greent_sites: bool,
}

/// The first bytes of [`RUNNER_INFO`]. Built at run time, so that this
/// constant is not itself found in a binary.
fn info_tag() -> String {
    ["AYU-RUNNER", "-INFO:"].concat()
}

/// `1` in a runner with a compiler.
#[cfg(feature = "runner")]
macro_rules! jit_flag {
    () => {
        "1"
    };
}
#[cfg(not(feature = "runner"))]
macro_rules! jit_flag {
    () => {
        "0"
    };
}

/// This binary's [`RunnerInfo`], as it is written into it: `ayu-runner
/// --runner-info` and `ayu --runner-info` print it.
pub const RUNNER_INFO: &str = concat!(
    "AYU-RUNNER-INFO:version=",
    env!("CARGO_PKG_VERSION"),
    ";target=",
    env!("AYU_TARGET"),
    ";wasmtime=",
    env!("AYU_WASMTIME"),
    ";jit=",
    jit_flag!(),
    ";net=1",
    ";fs=1",
    ";modules=1",
    ";greent_sites=1",
    ";\n"
);

impl RunnerInfo {
    /// Parses the text of a [`RUNNER_INFO`] after its tag.
    fn parse(text: &[u8]) -> Option<RunnerInfo> {
        let end = text.iter().take(512).position(|&b| b == b'\n')?;
        let text = std::str::from_utf8(&text[..end]).ok()?;
        let mut info = RunnerInfo {
            version: String::new(),
            target: String::new(),
            wasmtime: String::new(),
            jit: false,
            net: false,
            fs: false,
            modules: false,
            greent_sites: false,
        };
        for field in text.split(';').filter(|f| !f.is_empty()) {
            let (k, v) = field.split_once('=')?;
            match k {
                "version" => info.version = v.into(),
                "target" => info.target = v.into(),
                "wasmtime" => info.wasmtime = v.into(),
                "jit" => info.jit = v == "1",
                "net" => info.net = v == "1",
                "fs" => info.fs = v == "1",
                "modules" => info.modules = v == "1",
                "greent_sites" => info.greent_sites = v == "1",
                // Fields of later versions.
                _ => {}
            }
        }
        (!info.version.is_empty() && !info.target.is_empty()).then_some(info)
    }

    /// The info written into a runner binary, if it has one: a runner from
    /// before this format has none.
    pub fn find(binary: &[u8]) -> Option<RunnerInfo> {
        let tag = info_tag();
        let tag = tag.as_bytes();
        let mut at = 0;
        while let Some(i) = find_bytes(&binary[at..], tag) {
            let after = at + i + tag.len();
            if let Some(info) = RunnerInfo::parse(&binary[after..]) {
                return Some(info);
            }
            at = after;
        }
        None
    }

    /// This binary's own.
    pub fn this() -> RunnerInfo {
        RunnerInfo::parse(&RUNNER_INFO.as_bytes()[info_tag().len()..]).expect("RUNNER_INFO")
    }
}

/// Where `needle` first occurs in `hay`.
fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut from = 0;
    while let Some(i) = hay[from..].iter().position(|&b| b == first) {
        let at = from + i;
        if hay[at + 1..].starts_with(rest) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// Runs the program this executable carries, if it carries one: its `main`,
/// with every argument as the program's (`args()`). Spans go to OTLP when
/// `OTEL_EXPORTER_OTLP_ENDPOINT` is set, as with `ayu run`. `None` if the
/// executable carries no program; a failure is an error.
#[cfg(feature = "run")]
pub fn run_embedded() -> Option<anyhow::Result<()>> {
    let (found, payload) = match read_embedded() {
        Ok(Some(p)) => p,
        Ok(None) => return None,
        Err(e) => return Some(Err(anyhow::anyhow!("{e}"))),
    };
    Some(run_payload(found.kind, &payload, found.debug))
}

/// The payload at the end of this executable's file, checked. Only the end of
/// the file is read unless a trailer is there.
#[cfg(feature = "run")]
fn read_embedded() -> Result<Option<(Found, Vec<u8>)>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let Some(mut file) = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::File::open(p).ok())
    else {
        return Ok(None);
    };
    let io = |e: std::io::Error| format!("reading this executable: {e}");
    let size = file.seek(SeekFrom::End(0)).map_err(io)?;
    let n = size.min(TRAILER as u64);
    let mut tail = vec![0u8; n as usize];
    file.seek(SeekFrom::End(-(n as i64))).map_err(io)?;
    file.read_exact(&mut tail).map_err(io)?;
    let Some(found) = trailer(&tail, size)? else {
        return Ok(None);
    };
    let mut payload = vec![0u8; found.len];
    file.seek(SeekFrom::Start(found.start as u64)).map_err(io)?;
    file.read_exact(&mut payload).map_err(io)?;
    verify(&found, &payload)?;
    Ok(Some((found, payload)))
}

/// Runs a payload: see [`run_embedded`].
#[cfg(feature = "run")]
fn run_payload(kind: Kind, payload: &[u8], debug: bool) -> anyhow::Result<()> {
    use anyhow::{anyhow, bail};
    crate::runtime::handle_signals(|| {});
    crate::admin::start(true)?;
    let otlp = crate::trace::otlp_endpoint();
    let options = crate::runtime::RunOptions {
        echo: true,
        trace: otlp.is_some(),
        perf_map: false,
        seed: None,
        path: None,
        replay: None,
        args: std::sync::Arc::new(std::env::args().skip(1).collect()),
        listening: None,
        why: None,
        virtual_time: false,
        skip_scales: false,
        choices: None,
        case: None,
        max_work: None,
        debug: crate::runtime::debug_from_env(debug),
        // Drawn once, the same in every task on either runtime.
        hash_seed: Some(crate::runtime::run_hash_seed()?),
        // A module with threads runs on greent (SPEC §8.4), as under `ayu
        // run`, unless AYU_RUNTIME=threads, or the run traces.
        greent: crate::runtime::greent_selected()?,
        mutant: None,
    };
    let (called, sites) = match kind {
        Kind::Precompiled => {
            let p = Precompiled::decode(payload).map_err(|e| anyhow!("{e}"))?;
            let this = RunnerInfo::this();
            let misfit = |e: anyhow::Error| {
                anyhow!(
                    "the program's precompiled code does not fit this runner ({} on {}, Wasmtime {}): {e}\n\
                     build the executable again with `ayu build --exe --runner <this runner>`",
                    this.version,
                    this.target,
                    this.wasmtime
                )
            };
            let entry_of =
                |sites: &[u8]| crate::entry::entry("main", crate::entry::Ends::of_module(sites));
            match p.greent {
                Some(code) if options.greent_fits() => {
                    // The sites of the module this code is of.
                    let sites = p.greent_sites.unwrap_or(p.sites).to_vec();
                    // Safety: as below.
                    let loaded =
                        unsafe { crate::runtime::GreentCode::new(code) }?.map_err(misfit)?;
                    let called = loaded.call(sites.clone(), entry_of(&sites), &[], options);
                    (called, sites)
                }
                _ => {
                    let sites = p.sites.to_vec();
                    let entry = entry_of(&sites);
                    // Safety: the code is the payload `ayu build --exe` wrote,
                    // whole (its SHA-256 matches), and Wasmtime checks that it
                    // was compiled for this Wasmtime, platform and settings.
                    let runner = unsafe {
                        crate::runtime::Runner::precompiled(p.code, p.threaded, sites.clone())
                    }
                    .map_err(misfit)?;
                    (runner.call(entry, &[], options), sites)
                }
            }
        }
        // A module with threads runs on greent, compiled here.
        #[cfg(feature = "runner")]
        Kind::Wasm => (
            crate::runtime::run_with(
                payload,
                crate::entry::entry("main", crate::entry::Ends::of_module(payload)),
                &[],
                options,
            ),
            payload.to_vec(),
        ),
        #[cfg(not(feature = "runner"))]
        Kind::Wasm => bail!(
            "this executable carries a Wasm module, and its runner (ayu-runner) has no \
             compiler: it runs only precompiled code\n\
             build the executable again with an ayu that has this runner's target"
        ),
    };
    // `main`'s exit status (SPEC §6.1).
    let ends = crate::entry::Ends::of_module(&sites);
    let (host, failure, status) = match called {
        Ok((result, host)) => {
            let entry = crate::entry::entry("main", ends);
            match crate::entry::status(entry, ends, result) {
                Some(Err(e)) => (host, Some(e), 0),
                Some(Ok(status)) => (host, None, status),
                None => (host, None, 0),
            }
        }
        Err(e) => {
            let f = e.downcast::<crate::runtime::Failure>()?;
            (f.host, Some(f.message), 0)
        }
    };
    if let (Some(rec), Some(url)) = (&host.trace, &otlp) {
        let name = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "ayu".into());
        let service = std::env::var("OTEL_SERVICE_NAME").unwrap_or_else(|_| name.clone());
        let otel = crate::semconv::Otel::of_module(&sites).map_err(|e| anyhow::anyhow!(e))?;
        let sites = crate::runtime::sites(&sites);
        let spans = crate::trace::all_spans(rec, &sites, rec.now(), failure.as_deref());
        let body = crate::trace::otlp_json(
            &spans,
            &service,
            &name,
            rec.start_unix_nanos,
            rec.seed,
            otel,
        );
        crate::trace::export_otlp(url, &body)?;
    }
    if let Some(msg) = failure {
        bail!("{msg}");
    }
    let status = crate::runtime::stopped_status().unwrap_or(status);
    if status != 0 {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        std::process::exit(status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks() {
        let exe = pack(b"runner", Kind::Wasm, b"\0asm module", false);
        assert_eq!(unpack(&exe), Ok(Some((Kind::Wasm, &b"\0asm module"[..]))));
        assert_eq!(unpack(b"runner"), Ok(None));
        assert!(!locate(&exe).unwrap().unwrap().debug);
        // Packing again replaces the payload.
        let again = pack(&exe, Kind::Precompiled, b"other", true);
        assert!(locate(&again).unwrap().unwrap().debug);
        assert_eq!(unpack(&again), Ok(Some((Kind::Precompiled, &b"other"[..]))));
        assert!(again.starts_with(b"runner"));
        assert_eq!(again.len(), 6 + 5 + TRAILER);
        // A changed byte is refused.
        let mut bad = again.clone();
        bad[7] ^= 1;
        assert!(unpack(&bad).unwrap_err().contains("checksum"));
        // A length past the start is damaged.
        let mut bad = again.clone();
        let at = bad.len() - 24;
        bad[at..at + 8].copy_from_slice(&100u64.to_le_bytes());
        assert!(unpack(&bad).is_err());
        // A kind this version does not know.
        let mut bad = again;
        let at = bad.len() - 16;
        bad[at] = 9;
        assert!(unpack(&bad).unwrap_err().contains("kind"));
    }

    #[test]
    fn reads_the_first_format() {
        let exe = pack_v1(b"runner", b"\0asm module");
        assert!(exe.ends_with(MAGIC_V1));
        assert_eq!(unpack(&exe), Ok(Some((Kind::Wasm, &b"\0asm module"[..]))));
        // The new format replaces it.
        let again = pack(&exe, Kind::Wasm, b"m", false);
        assert_eq!(again.len(), 6 + 1 + TRAILER);
    }

    #[test]
    fn precompiled_payloads_round_trip() {
        let p = Precompiled {
            threaded: true,
            sites: b"sites",
            greent: None,
            greent_sites: None,
            code: b"code",
            net: false,
            fs: false,
            modules: false,
        };
        assert_eq!(Precompiled::decode(&p.encode()), Ok(p.clone()));
        let g = Precompiled {
            greent: Some(b"green code"),
            ..p
        };
        assert_eq!(Precompiled::decode(&g.encode()), Ok(g.clone()));
        // Its length past the end is damaged.
        let mut bad = g.encode();
        bad.truncate(8 + 5 + 8 + 3);
        assert!(Precompiled::decode(&bad).unwrap_err().contains("damaged"));
        // The sites of greent's code, when it is of another module.
        let s = Precompiled {
            greent_sites: Some(b"green sites"),
            ..g.clone()
        };
        let encoded = s.encode();
        assert_eq!(Precompiled::decode(&encoded), Ok(s.clone()));
        assert_eq!(encoded.len(), g.encode().len() + 4 + 11);
        // Cut short, they are damaged; and without greent's code there are
        // none to write.
        let mut bad = encoded.clone();
        bad.truncate(8 + 5 + 8 + 10 + 4 + 3);
        assert!(Precompiled::decode(&bad).unwrap_err().contains("damaged"));
        let none = Precompiled {
            greent_sites: Some(b"green sites"),
            ..p.clone()
        };
        assert_eq!(Precompiled::decode(&none.encode()), Ok(p.clone()));
        let mut bad = p.encode();
        bad[0] |= 32;
        assert!(Precompiled::decode(&bad).unwrap_err().contains("damaged"));
        // Peers: the sites carry them, and a payload that says it has them
        // and does not is damaged.
        let peers = crate::peers::Peers::decode("connect api.example.com:443\n").unwrap();
        let sites = crate::peers::embed(
            custom_sections(&wasm_encoder::Module::new().finish()),
            &peers,
        );
        let n = Precompiled {
            sites: &sites,
            net: true,
            ..p.clone()
        };
        assert_eq!(Precompiled::decode(&n.encode()), Ok(n.clone()));
        assert_eq!(crate::peers::in_module(n.sites), Ok(Some(peers)));
        let lying = Precompiled {
            net: true,
            ..p.clone()
        };
        assert!(
            Precompiled::decode(&lying.encode())
                .unwrap_err()
                .contains("damaged")
        );
        // Directories, the same way.
        let dirs = crate::dirs::Dirs::decode("read data\nwrite out\n").unwrap();
        let sites = crate::dirs::embed(
            custom_sections(&wasm_encoder::Module::new().finish()),
            &dirs,
        );
        let f = Precompiled {
            sites: &sites,
            fs: true,
            ..p.clone()
        };
        assert_eq!(Precompiled::decode(&f.encode()), Ok(f.clone()));
        assert_eq!(crate::dirs::in_module(f.sites), Ok(Some(dirs)));
        let lying = Precompiled {
            fs: true,
            ..p.clone()
        };
        assert!(
            Precompiled::decode(&lying.encode())
                .unwrap_err()
                .contains("damaged")
        );
        // Modules' own lists, with the owners of the functions.
        let sites = crate::peers::embed_text(
            crate::owners::naming(&["main"]),
            crate::owners::SECTION,
            ". main\n",
        );
        // What a payload keeps of a module with owners: its names too.
        assert_eq!(custom_sections(&sites), sites);
        let m = Precompiled {
            sites: &sites,
            modules: true,
            ..p.clone()
        };
        assert_eq!(Precompiled::decode(&m.encode()), Ok(m.clone()));
        let lying = Precompiled {
            modules: true,
            ..p.clone()
        };
        assert!(
            Precompiled::decode(&lying.encode())
                .unwrap_err()
                .contains("damaged")
        );
        // A flag this version does not know.
        assert!(Precompiled::decode(b"\x20\0\0\0\0\0\0\0").is_err());
        assert!(Precompiled::decode(b"\0\0\0\0\x09\0\0\0").is_err());
    }

    #[test]
    fn finds_the_runner_info_in_a_binary() {
        let this = RunnerInfo::this();
        assert_eq!(this.version, env!("CARGO_PKG_VERSION"));
        let mut binary = b"\x7fELF...".to_vec();
        binary.extend_from_slice(info_tag().as_bytes());
        binary.extend_from_slice(b"garbage");
        binary.extend_from_slice(RUNNER_INFO.as_bytes());
        binary.extend_from_slice(b"\0more");
        assert_eq!(RunnerInfo::find(&binary), Some(this));
        assert_eq!(RunnerInfo::find(b"no info here"), None);
    }
}
