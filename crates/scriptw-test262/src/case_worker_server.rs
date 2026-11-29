//! Bounded, sequential requests share immutable compiler caches, never a Realm.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::case_process::{CaseDeadline, CaseProcess, PipeExchangeError};
use super::{ConformanceRunVerdict, RunConfig, SuiteConfig, TestExecutionId};

pub(super) const CASE_LIMIT: u64 = 64;
pub(super) const FRAME_LIMIT: usize = 16 * 1024;
const DEFAULT_RSS_RETIREMENT_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(target_os = "linux")]
const WORKER_RSS_LIMIT_ENV: &str = "SCRIPTW_TEST262_WORKER_RSS_LIMIT_BYTES";
const POOL_WORKERS_ENV: &str = "SCRIPTW_TEST262_WORKER_POOL_WIDTH";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    sequence: u64,
    test_id: TestExecutionId,
    snapshot_dir: PathBuf,
    snapshot_name: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Outcome {
    Passed,
    Failed,
    WorkerFailure,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    sequence: u64,
    test_id: TestExecutionId,
    outcome: Outcome,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retire: bool,
}

#[cfg(any(target_os = "linux", test))]
fn parse_status_rss_anon_bytes(status: &str) -> Option<u64> {
    for line in status.lines() {
        let Some(rest) = line.strip_prefix("RssAnon:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let value = parts.next()?.parse::<u64>().ok()?;
        let multiplier = match parts.next() {
            Some("kB") | Some("KiB") => 1024u64,
            Some("B") | None => 1u64,
            Some("mB") | Some("MiB") => 1024 * 1024,
            Some(_) => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        return value.checked_mul(multiplier);
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_statm_rss_bytes(statm: &str, page_size: u64) -> Option<u64> {
    let resident_pages = statm.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    resident_pages.checked_mul(page_size)
}

#[cfg(any(target_os = "linux", test))]
fn process_rss_bytes_from_readers(
    read_status: impl FnOnce() -> Option<String>,
    read_statm: impl FnOnce() -> Option<(String, u64)>,
) -> Option<u64> {
    // Prefer anonymous RSS (`RssAnon:`) over total resident pages in
    // `/proc/self/statm`, which includes shared file-backed mmap pages (such
    // as precompiled Wasmtime/AOT images) and would otherwise retire fresh
    // workers after every case.
    if let Some(anon_rss) = read_status().and_then(|status| parse_status_rss_anon_bytes(&status)) {
        return Some(anon_rss);
    }
    let (statm, page_size) = read_statm()?;
    if page_size == 0 {
        return None;
    }
    parse_statm_rss_bytes(&statm, page_size)
}

#[cfg(any(target_os = "linux", test))]
fn rss_retirement_limit_bytes(cgroup_memory_max: Option<u64>, worker_count: usize) -> u64 {
    let workers = worker_count.max(1) as u64;
    match cgroup_memory_max {
        Some(limit) if limit > 0 => {
            let per_worker = limit / workers.saturating_mul(2);
            DEFAULT_RSS_RETIREMENT_LIMIT_BYTES.min(per_worker.max(1))
        }
        _ => DEFAULT_RSS_RETIREMENT_LIMIT_BYTES,
    }
}

#[cfg(any(target_os = "linux", test))]
fn should_retire_for_rss(rss_bytes: Option<u64>, limit_bytes: u64) -> bool {
    rss_bytes.is_some_and(|rss| rss > limit_bytes)
}

#[cfg(any(target_os = "linux", test))]
fn parse_cgroup_memory_limit(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "max" {
        return None;
    }
    let value = trimmed.parse::<u64>().ok()?;
    if value == 0 || value >= (1u64 << 60) {
        return None;
    }
    Some(value)
}

#[cfg(target_os = "linux")]
fn cgroup_memory_max_bytes() -> Option<u64> {
    let membership = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let mut min_limit: Option<u64> = None;

    if let Some(relative) = membership
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(|path| path.trim_start_matches('/'))
    {
        let root = Path::new("/sys/fs/cgroup");
        let mut current = if relative.is_empty() {
            root.to_path_buf()
        } else {
            root.join(relative)
        };
        loop {
            if !current.starts_with(root) {
                break;
            }
            if let Ok(raw) = std::fs::read_to_string(current.join("memory.max")) {
                if let Some(limit) = parse_cgroup_memory_limit(&raw) {
                    min_limit = Some(min_limit.map_or(limit, |prev| prev.min(limit)));
                }
            }
            if current == root {
                break;
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent.to_path_buf();
        }
    }

    if min_limit.is_some() {
        return min_limit;
    }

    for line in membership.lines() {
        let mut parts = line.splitn(3, ':');
        let _id = parts.next();
        let controllers = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("").trim_start_matches('/');
        if controllers
            .split(',')
            .any(|controller| controller == "memory")
        {
            let root = Path::new("/sys/fs/cgroup/memory");
            let mut current = if path.is_empty() {
                root.to_path_buf()
            } else {
                root.join(path)
            };
            loop {
                if !current.starts_with(root) {
                    break;
                }
                if let Ok(raw) = std::fs::read_to_string(current.join("memory.limit_in_bytes")) {
                    if let Some(limit) = parse_cgroup_memory_limit(&raw) {
                        min_limit = Some(min_limit.map_or(limit, |prev| prev.min(limit)));
                    }
                }
                if current == root {
                    break;
                }
                let Some(parent) = current.parent() else {
                    break;
                };
                current = parent.to_path_buf();
            }
        }
    }

    min_limit
}

#[cfg(target_os = "linux")]
fn current_process_rss_bytes() -> Option<u64> {
    process_rss_bytes_from_readers(
        || std::fs::read_to_string("/proc/self/status").ok(),
        || {
            let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            let page_size = u64::try_from(page_size).ok().filter(|&size| size > 0)?;
            let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
            Some((statm, page_size))
        },
    )
}

#[cfg(target_os = "linux")]
fn configured_rss_retirement_limit_bytes() -> u64 {
    if let Some(explicit) = std::env::var(WORKER_RSS_LIMIT_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&limit| limit > 0)
    {
        return explicit;
    }
    let pool_workers = std::env::var(POOL_WORKERS_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|&count| count > 0)
        .unwrap_or(1);
    rss_retirement_limit_bytes(cgroup_memory_max_bytes(), pool_workers)
}

#[cfg(target_os = "linux")]
fn post_case_rss_exceeds_limit(limit_bytes: u64) -> bool {
    should_retire_for_rss(current_process_rss_bytes(), limit_bytes)
}

#[cfg(not(target_os = "linux"))]
fn configured_rss_retirement_limit_bytes() -> u64 {
    DEFAULT_RSS_RETIREMENT_LIMIT_BYTES
}

#[cfg(not(target_os = "linux"))]
fn post_case_rss_exceeds_limit(_limit_bytes: u64) -> bool {
    false
}

fn frame<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    if bytes.len() > FRAME_LIMIT {
        return Err("case worker protocol frame exceeds its byte limit".into());
    }
    Ok(bytes)
}

fn read_request(reader: &mut impl BufRead) -> Result<Option<Request>, String> {
    let mut bytes = Vec::new();
    reader
        .take((FRAME_LIMIT + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > FRAME_LIMIT || bytes.last() != Some(&b'\n') {
        return Err("case worker request is oversized or unterminated".into());
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("invalid case worker request: {error}"))
}

/// The CLI owns stdin/stdout; user-program output remains typed host events.
pub(super) fn serve(config: SuiteConfig, run: RunConfig) -> Result<(), String> {
    if run.filter.is_some()
        || run.resume
        || run.shard_index != 0
        || run.shard_count != 1
        || run.max_matrix_nodes.is_some()
        || config.worker_count != 1
    {
        return Err("case worker server requires fresh, unsharded single-case requests".into());
    }
    // The suite/harness is immutable for this bounded session. Cache source
    // bytes, never its executed JS state: every request still gets a new Engine.
    let preludes = std::cell::OnceCell::new();
    let rss_limit_bytes = configured_rss_retirement_limit_bytes();
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    for sequence in 1..=CASE_LIMIT {
        let Some(request) = read_request(&mut input)? else {
            return Ok(());
        };
        if request.sequence != sequence {
            return Err("case worker request sequence is out of order".into());
        }
        let preludes = preludes
            .get_or_init(|| super::load_preludes(&config))
            .as_ref()
            .map_err(String::clone)?;
        let mut case_config = config.clone();
        case_config.snapshot_dir = request.snapshot_dir;
        case_config.reuse_case_workers = true;
        let mut case_run = run.clone();
        case_run.snapshot_name = request.snapshot_name;
        case_run.filter = Some(request.test_id.wire_key());
        // This existing entry discovers exactly one ID and creates/join a new
        // execution thread. The Engine, Realm, Store, roots and agents belong
        // only to this request and are gone before its snapshot is acknowledged.
        let summary = super::run_case_worker_with_preludes(case_config, case_run, Some(preludes))?;
        let outcome = match summary.verdict()? {
            ConformanceRunVerdict::Passed { total } if total.get() == 1 => Outcome::Passed,
            ConformanceRunVerdict::Failed { total, failed }
                if total.get() == 1 && failed.get() == 1 =>
            {
                let failure = &summary.failures[0];
                let suspect = match failure.kind {
                    super::FailureKind::HostHarness | super::FailureKind::WasmBackend => true,
                    super::FailureKind::Parser
                    | super::FailureKind::EarlyError
                    | super::FailureKind::Lowering
                    | super::FailureKind::Runtime
                    | super::FailureKind::Unsupported => false,
                };
                if suspect
                    || failure.outcome == super::OutcomeKind::Crash
                    || !summary.timeouts.is_empty()
                {
                    Outcome::WorkerFailure
                } else {
                    Outcome::Failed
                }
            }
            _ => return Err("case worker response requires exactly one completed case".into()),
        };
        let failed = outcome == Outcome::WorkerFailure;
        let rss_exceeded = post_case_rss_exceeds_limit(rss_limit_bytes);
        let retire = failed || rss_exceeded;
        output
            .write_all(&frame(&Reply {
                sequence,
                test_id: request.test_id,
                outcome,
                retire,
            })?)
            .and_then(|()| output.flush())
            .map_err(|error| error.to_string())?;
        if retire {
            return Ok(());
        }
    }
    Ok(())
}

struct Session {
    process: CaseProcess,
    completed: u64,
    retire_after_reply: bool,
}

/// The pool slot owns the live session and all reuse/retirement decisions.
/// Callers cannot reuse a process after a malformed, late or exhausted reply.
#[derive(Default)]
pub(super) struct Worker {
    session: Option<Session>,
}

pub(super) enum RequestCompletion {
    Completed {
        outcome: Outcome,
        retirement: Result<(), String>,
    },
    TimedOut {
        retirement: Result<(), String>,
    },
    Failed {
        primary: String,
        abrupt_worker_crash: bool,
        retirement: Result<(), String>,
    },
}

impl Worker {
    pub(super) fn request(
        &mut self,
        binary: &Path,
        config: &SuiteConfig,
        run: &RunConfig,
        test_id: &TestExecutionId,
        snapshot_dir: &Path,
        snapshot_name: &str,
        deadline: CaseDeadline,
    ) -> RequestCompletion {
        let result = (|| -> Result<Option<Outcome>, PipeExchangeError> {
            if self.session.is_none() {
                self.session = Some(
                    Session::spawn(binary, config, run, deadline)
                        .map_err(PipeExchangeError::Harness)?,
                );
            }
            self.session
                .as_mut()
                .expect("session admitted above")
                .request(test_id, snapshot_dir, snapshot_name, deadline)
        })();
        match result {
            Err(PipeExchangeError::AbruptWorkerCrash(primary)) => RequestCompletion::Failed {
                primary,
                abrupt_worker_crash: true,
                retirement: self.retire(),
            },
            Err(PipeExchangeError::Harness(primary)) => RequestCompletion::Failed {
                primary,
                abrupt_worker_crash: false,
                retirement: self.retire(),
            },
            Ok(None) => RequestCompletion::TimedOut {
                retirement: self.retire(),
            },
            Ok(Some(outcome)) => {
                let retirement = if outcome == Outcome::WorkerFailure
                    || self
                        .session
                        .as_ref()
                        .expect("completed request owns session")
                        .exhausted()
                {
                    self.retire()
                } else {
                    Ok(())
                };
                RequestCompletion::Completed {
                    outcome,
                    retirement,
                }
            }
        }
    }

    pub(super) fn retire(&mut self) -> Result<(), String> {
        match self.session.take() {
            Some(mut session) => session.retire(),
            None => Ok(()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Explicit retirement reports errors; unwinding still owns cleanup.
        let _ = self.retire();
    }
}

impl Session {
    pub(super) fn spawn(
        binary: &Path,
        config: &SuiteConfig,
        run: &RunConfig,
        deadline: CaseDeadline,
    ) -> Result<Self, String> {
        let mut command = Command::new(binary);
        command
            .arg("--jobs")
            .arg(scriptw_engine::compilation_jobs().to_string())
            .arg("test262")
            .arg("__case-worker-server-v1")
            .arg("--suite-root")
            .arg(&config.suite_root)
            .arg("--case-suite-output")
            .arg(config.source_output_root())
            .arg("--threads")
            .arg("1")
            .arg("--timeout-ms")
            .arg(config.timeout_ms.to_string())
            .arg("--execution-backend")
            .arg(run.execution_backend.as_str())
            .env(POOL_WORKERS_ENV, config.worker_count.max(1).to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        super::append_case_harness(&mut command, &config.local_harness);
        let process = CaseProcess::spawn(&mut command, deadline)?;
        Ok(Self {
            process,
            completed: 0,
            retire_after_reply: false,
        })
    }

    pub(super) fn request(
        &mut self,
        test_id: &TestExecutionId,
        snapshot_dir: &Path,
        snapshot_name: &str,
        deadline: CaseDeadline,
    ) -> Result<Option<Outcome>, PipeExchangeError> {
        if self.completed >= CASE_LIMIT {
            return Err(PipeExchangeError::Harness(
                "case worker lifetime is exhausted".into(),
            ));
        }
        let sequence = self.completed + 1;
        let request = frame(&Request {
            sequence,
            test_id: test_id.clone(),
            snapshot_dir: snapshot_dir.to_owned(),
            snapshot_name: snapshot_name.to_owned(),
        })
        .map_err(PipeExchangeError::Harness)?;
        let Some(bytes) = self.process.exchange(&request, deadline, FRAME_LIMIT)? else {
            return Ok(None);
        };
        let reply: Reply = serde_json::from_slice(&bytes).map_err(|error| {
            PipeExchangeError::Harness(format!("invalid case worker response: {error}"))
        })?;
        if reply.sequence != sequence || reply.test_id != *test_id {
            return Err(PipeExchangeError::Harness(
                "case worker response does not match the admitted request".into(),
            ));
        }
        self.completed = sequence;
        self.retire_after_reply = reply.retire;
        Ok(Some(reply.outcome))
    }

    pub(super) fn exhausted(&self) -> bool {
        self.completed == CASE_LIMIT || self.retire_after_reply
    }

    pub(super) fn retire(&mut self) -> Result<(), String> {
        self.process.retire()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn requests_reject_unknown_fields_oversize_and_truncation() {
        assert!(read_request(&mut Cursor::new(b"{\"extra\":true}\n")).is_err());
        assert!(read_request(&mut Cursor::new(vec![b'x'; FRAME_LIMIT + 2])).is_err());
        assert!(read_request(&mut Cursor::new(b"{}")).is_err());
        assert!(read_request(&mut Cursor::new(b"")).unwrap().is_none());
    }

    #[test]
    #[cfg(unix)]
    fn pool_retires_bad_timed_out_and_exhausted_sessions_before_reuse() {
        let id = TestExecutionId::parse_wire_key("raw-script:language/a.js").unwrap();
        let config = SuiteConfig::default();
        for (reply, completed, expected) in [
            ("not JSON".to_owned(), 0, "failure"),
            (String::new(), 0, "timeout"),
            (
                format!(
                    r#"{{"sequence":{CASE_LIMIT},"test_id":"raw-script:language/a.js","outcome":"passed"}}"#
                ),
                CASE_LIMIT - 1,
                "passed",
            ),
            (
                r#"{"sequence":1,"test_id":"raw-script:language/a.js","outcome":"worker-failure"}"#
                    .into(),
                0,
                "worker-failure",
            ),
        ] {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg("read line; if [ -n \"$1\" ]; then printf '%s\\n' \"$1\"; fi; read another")
                .arg("worker")
                .arg(reply)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            let deadline =
                CaseDeadline::new(500, scriptw_engine::ExecutionBackend::SpecExec).unwrap();
            let mut worker = Worker {
                session: Some(Session {
                    process: CaseProcess::spawn(&mut command, deadline).unwrap(),
                    completed,
                    retire_after_reply: false,
                }),
            };
            let run = RunConfig::default();
            match worker.request(
                Path::new("absent-worker"),
                &config,
                &run,
                &id,
                Path::new("snapshot"),
                "case",
                deadline,
            ) {
                RequestCompletion::Failed {
                    abrupt_worker_crash,
                    retirement,
                    ..
                } => {
                    assert_eq!(expected, "failure");
                    assert!(!abrupt_worker_crash);
                    retirement.unwrap();
                }
                RequestCompletion::TimedOut { retirement } => {
                    assert_eq!(expected, "timeout");
                    retirement.unwrap();
                }
                RequestCompletion::Completed {
                    outcome,
                    retirement,
                } => {
                    retirement.unwrap();
                    assert_eq!(
                        match outcome {
                            Outcome::Passed => "passed",
                            Outcome::WorkerFailure => "worker-failure",
                            Outcome::Failed => "failed",
                        },
                        expected
                    );
                }
            }
            assert!(
                worker.session.is_none(),
                "{expected} session was kept reusable"
            );
            // A new request must spawn: the deliberately absent binary must
            // fail immediately rather than write to the former process.
            match worker.request(
                Path::new("absent-worker"),
                &config,
                &run,
                &id,
                Path::new("snapshot"),
                "case",
                CaseDeadline::new(500, scriptw_engine::ExecutionBackend::SpecExec).unwrap(),
            ) {
                RequestCompletion::Failed {
                    primary,
                    abrupt_worker_crash,
                    retirement,
                } => {
                    assert!(!primary.is_empty());
                    assert!(!abrupt_worker_crash);
                    retirement.unwrap();
                }
                _ => panic!("retired process was reused"),
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn terminal_replies_must_match_both_sequence_and_execution_id() {
        for reply in [
            r#"{"sequence":2,"test_id":"raw-script:language/a.js","outcome":"passed"}"#,
            r#"{"sequence":1,"test_id":"raw-script:language/b.js","outcome":"passed"}"#,
        ] {
            let mut command = Command::new("sh");
            command
                .arg("-c")
                .arg("read line; printf '%s\\n' \"$1\"")
                .arg("worker")
                .arg(reply)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            let deadline =
                CaseDeadline::new(500, scriptw_engine::ExecutionBackend::SpecExec).unwrap();
            let mut session = Session {
                process: CaseProcess::spawn(&mut command, deadline).unwrap(),
                completed: 0,
                retire_after_reply: false,
            };
            let id = TestExecutionId::parse_wire_key("raw-script:language/a.js").unwrap();
            let error = session
                .request(&id, Path::new("snapshot"), "case", deadline)
                .unwrap_err();
            assert!(
                matches!(&error, PipeExchangeError::Harness(msg) if msg.contains("does not match")),
                "{error:?}"
            );
            assert_eq!(session.completed, 0);
            session.retire().unwrap();
        }
    }

    #[test]
    #[cfg(unix)]
    fn process_crash_cannot_publish_a_terminal_pass() {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("read line; exit 7")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let deadline = CaseDeadline::new(500, scriptw_engine::ExecutionBackend::SpecExec).unwrap();
        let mut session = Session {
            process: CaseProcess::spawn(&mut command, deadline).unwrap(),
            completed: 0,
            retire_after_reply: false,
        };
        let id = TestExecutionId::parse_wire_key("raw-script:language/a.js").unwrap();
        let error = session
            .request(&id, Path::new("snapshot"), "case", deadline)
            .unwrap_err();
        assert!(
            matches!(&error, PipeExchangeError::AbruptWorkerCrash(msg) if msg.contains("crashed")),
            "{error:?}"
        );
        assert_eq!(session.completed, 0);
        session.retire().unwrap();
    }

    #[test]
    fn rss_threshold_parses_status_rss_anon_with_statm_fallback() {
        let sample_status = "\
Name:\tscriptw
VmRSS:\t  524288 kB
RssAnon:\t   24576 kB
RssFile:\t  499712 kB
RssShmem:\t       0 kB
";
        assert_eq!(
            parse_status_rss_anon_bytes(sample_status),
            Some(24576 * 1024)
        );
        assert_eq!(parse_status_rss_anon_bytes("RssAnon:\t0 kB\n"), Some(0));
        assert_eq!(
            parse_status_rss_anon_bytes("RssAnon: 1024 KiB\n"),
            Some(1024 * 1024)
        );
        assert_eq!(
            parse_status_rss_anon_bytes("RssAnon: 2 MiB\n"),
            Some(2 * 1024 * 1024)
        );
        assert_eq!(parse_status_rss_anon_bytes("VmRSS: 524288 kB\n"), None);
        assert_eq!(parse_status_rss_anon_bytes("RssAnon: nope kB\n"), None);
        assert_eq!(parse_status_rss_anon_bytes("RssAnon: 100 bogus\n"), None);
        assert_eq!(parse_status_rss_anon_bytes("RssAnon: 100 kB extra\n"), None);
        assert_eq!(
            parse_status_rss_anon_bytes(&format!("RssAnon: {} kB\n", u64::MAX)),
            None
        );

        // Prefers RssAnon (ignoring huge file-backed statm resident pages).
        assert_eq!(
            process_rss_bytes_from_readers(
                || Some(sample_status.to_string()),
                || panic!("statm fallback must not run when RssAnon is present"),
            ),
            Some(24576 * 1024)
        );
        // Zero RssAnon is valid and does not fall back to statm.
        assert_eq!(
            process_rss_bytes_from_readers(
                || Some("RssAnon:\t0 kB\n".to_string()),
                || panic!("statm fallback must not run when RssAnon is zero"),
            ),
            Some(0)
        );
        // Falls back to statm when status is absent or omits RssAnon.
        assert_eq!(
            process_rss_bytes_from_readers(
                || Some("VmRSS:\t524288 kB\n".to_string()),
                || Some(("1000 256 64 10 0 128 0\n".to_string(), 4096)),
            ),
            Some(256 * 4096)
        );
        assert_eq!(
            process_rss_bytes_from_readers(
                || None,
                || Some(("1000 256 64 10 0 128 0\n".to_string(), 4096)),
            ),
            Some(256 * 4096)
        );
    }

    #[test]
    fn rss_threshold_parses_statm_and_respects_cgroup_share() {
        assert_eq!(
            parse_statm_rss_bytes("1000 256 64 10 0 128 0\n", 4096),
            Some(256 * 4096)
        );
        assert_eq!(parse_statm_rss_bytes("1000", 4096), None);
        assert_eq!(parse_statm_rss_bytes("1000 not-a-number 0", 4096), None);

        assert_eq!(parse_cgroup_memory_limit("max\n"), None);
        assert_eq!(
            parse_cgroup_memory_limit("4294967296\n"),
            Some(4 * 1024 * 1024 * 1024)
        );
        assert_eq!(parse_cgroup_memory_limit("9223372036854771712\n"), None);

        let mib = 1024 * 1024;
        assert_eq!(rss_retirement_limit_bytes(None, 4), 512 * mib);
        assert_eq!(
            rss_retirement_limit_bytes(Some(4 * 1024 * mib), 1),
            512 * mib
        );
        assert_eq!(
            rss_retirement_limit_bytes(Some(4 * 1024 * mib), 4),
            512 * mib
        );
        assert_eq!(
            rss_retirement_limit_bytes(Some(2 * 1024 * mib), 4),
            256 * mib
        );
        assert_eq!(
            rss_retirement_limit_bytes(Some(4 * 1024 * mib), 8),
            256 * mib
        );
        assert_eq!(rss_retirement_limit_bytes(Some(256 * mib), 0), 128 * mib);

        assert!(!should_retire_for_rss(None, 512 * mib));
        assert!(!should_retire_for_rss(Some(512 * mib), 512 * mib));
        assert!(should_retire_for_rss(Some(512 * mib + 1), 512 * mib));
    }

    #[test]
    #[cfg(unix)]
    fn pool_retires_session_when_reply_requests_rss_retirement() {
        let id = TestExecutionId::parse_wire_key("raw-script:language/a.js").unwrap();
        let config = SuiteConfig::default();
        let run = RunConfig::default();
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("read line; printf '{\"sequence\":1,\"test_id\":\"raw-script:language/a.js\",\"outcome\":\"passed\",\"retire\":true}\\n'")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let deadline = CaseDeadline::new(500, scriptw_engine::ExecutionBackend::SpecExec).unwrap();
        let mut worker = Worker {
            session: Some(Session {
                process: CaseProcess::spawn(&mut command, deadline).unwrap(),
                completed: 0,
                retire_after_reply: false,
            }),
        };
        match worker.request(
            Path::new("absent-worker"),
            &config,
            &run,
            &id,
            Path::new("snapshot"),
            "case",
            deadline,
        ) {
            RequestCompletion::Completed {
                outcome,
                retirement,
            } => {
                assert_eq!(outcome, Outcome::Passed);
                retirement.unwrap();
            }
            _ => panic!("expected completed reply requesting retirement"),
        }
        assert!(
            worker.session.is_none(),
            "session with retire=true must be retired before reuse"
        );
    }
}
