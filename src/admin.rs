//! The admin server of `ayu run` and an executable (SPEC §12.9): `GET /livez`
//! and `GET /readyz` on a port of their own, `AYU_ADMIN_PORT`, for
//! Kubernetes's probes.
//!
//! It is the host's, not Ayu code, so a probe never waits behind the
//! program's requests: one thread accepts, and each connection is answered
//! on a thread of its own. Only `/readyz` runs Ayu code, the program's
//! readiness check (`@health(ready)`), on a thread of its own with a time
//! limit (see [`crate::runtime::call_ready_check`]).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The admin port, `AYU_ADMIN_PORT`, if it is set.
pub fn port() -> Option<u16> {
    std::env::var("AYU_ADMIN_PORT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .and_then(|v| v.trim().parse().ok())
}

/// How long `/readyz` waits for the readiness check: `AYU_READY_TIMEOUT_MS`,
/// or 800 ms, so that a probe with Kubernetes's default `timeoutSeconds` of
/// 1 hears why the program is not ready instead of timing out.
fn check_timeout() -> Duration {
    let ms = std::env::var("AYU_READY_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(800);
    Duration::from_millis(ms)
}

/// How long the host's socket table may be held before `/livez` fails.
const LIVE_WAIT: Duration = Duration::from_millis(500);

/// Starts the admin server if `AYU_ADMIN_PORT` is set, on every address (a
/// probe comes from the node, to the pod's address). With `checks`, the
/// program's readiness check answers `/readyz`; `ayu run --record` has
/// none, since the check would run Ayu code outside the recording.
pub fn start(checks: bool) -> anyhow::Result<()> {
    let Some(port) = std::env::var("AYU_ADMIN_PORT")
        .ok()
        .filter(|v| !v.trim().is_empty())
    else {
        return Ok(());
    };
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("AYU_ADMIN_PORT is not a port: {port}"))?;
    let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| {
        anyhow::anyhow!("the admin server (AYU_ADMIN_PORT) cannot listen on port {port}: {e}")
    })?;
    if port == 0
        && let Ok(addr) = listener.local_addr()
    {
        eprintln!(
            "the admin server listens on port {} (AYU_ADMIN_PORT=0: the system chose it)",
            addr.port()
        );
    }
    if checks {
        crate::runtime::enable_ready_checks();
    }
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            std::thread::spawn(move || answer(conn));
        }
    });
    Ok(())
}

/// Reads one request and answers it, closing the connection.
fn answer(mut conn: TcpStream) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 8192 {
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next().unwrap_or("").split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let path = target.split('?').next().unwrap_or("");
    let (status, body) = match (method, path) {
        ("GET" | "HEAD", "/livez") => match live() {
            Ok(()) => (200, "ok\n".to_string()),
            Err(why) => (503, format!("not live: {why}\n")),
        },
        ("GET" | "HEAD", "/readyz") => match ready() {
            Ok(()) => (200, "ok\n".to_string()),
            Err(why) => (503, format!("not ready: {why}\n")),
        },
        ("GET" | "HEAD", _) => (
            404,
            "not found: the admin server has /livez and /readyz\n".into(),
        ),
        _ => (405, "method not allowed\n".to_string()),
    };
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Service Unavailable",
    };
    let mut response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if method != "HEAD" {
        response.push_str(&body);
    }
    let _ = conn.write_all(response.as_bytes());
}

/// Liveness: the host is not wedged. Every task is an OS thread, which the
/// OS schedules, so there is no scheduler of Ayu's own to stall; what can
/// wedge is the host, and the socket table every network call goes through
/// is where it would. A program that is only busy holds it for moments.
fn live() -> Result<(), String> {
    if crate::runtime::host_responsive(LIVE_WAIT) {
        Ok(())
    } else {
        Err(format!(
            "the host's socket table has been held for {} ms",
            LIVE_WAIT.as_millis()
        ))
    }
}

/// A readiness check still running, and when it started.
struct Running {
    started: Instant,
    result: Receiver<Option<Result<(), String>>>,
}

/// At most one readiness check runs at a time: a probe while one is running
/// waits for it, so a check that hangs does not pile up threads.
static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// Readiness: not once a shutdown has begun, nor before the program has a
/// listener open; then the program's readiness check, if it has one.
fn ready() -> Result<(), String> {
    if let Some(signal) = crate::runtime::shutting_down() {
        return Err(format!("shutting down ({signal})"));
    }
    if !crate::runtime::listener_open() {
        return Err("no listener is open".into());
    }
    if !crate::runtime::has_ready_check() {
        return Ok(());
    }
    let timeout = check_timeout();
    let mut running = RUNNING.lock().unwrap();
    let check = running.get_or_insert_with(|| {
        let (send, result) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(crate::runtime::call_ready_check());
        });
        Running {
            started: Instant::now(),
            result,
        }
    });
    let left = timeout.saturating_sub(check.started.elapsed());
    let outcome = match check.result.recv_timeout(left) {
        Ok(r) => {
            *running = None;
            // `None`: the run ended while it ran.
            r.unwrap_or(Ok(()))
        }
        Err(RecvTimeoutError::Timeout) => {
            return Err(format!(
                "the readiness check has not returned after {} ms (AYU_READY_TIMEOUT_MS is {})",
                check.started.elapsed().as_millis(),
                timeout.as_millis()
            ));
        }
        Err(RecvTimeoutError::Disconnected) => {
            *running = None;
            Err("the readiness check stopped".into())
        }
    };
    // A shutdown may have begun while it ran.
    if let Some(signal) = crate::runtime::shutting_down() {
        return Err(format!("shutting down ({signal})"));
    }
    outcome
}
