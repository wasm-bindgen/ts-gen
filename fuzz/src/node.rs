//! The JS half of the runtime oracle: a Node process for each thread that
//! runs cases, running `js/runner.mjs`, which takes a case a line and
//! answers a line.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;

const RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/js/runner.mjs");

/// A runner keeps every bridge it imported, so it's replaced after this
/// many cases.
const CASES: u32 = 500;

pub enum Error {
    /// There's no Node 26 to run on.
    Missing,
    /// The case failed, with what differed.
    Failed(String),
    /// The runner itself broke.
    Broken(String),
}

struct Runner {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    served: u32,
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `NODE`, else the newest Node 26+ of nvm, else a `node` on the path
/// that is one.
fn node() -> Option<&'static PathBuf> {
    static NODE: OnceLock<Option<PathBuf>> = OnceLock::new();
    NODE.get_or_init(|| {
        if let Ok(n) = std::env::var("NODE") {
            return Some(n.into());
        }
        let major = |v: &str| -> u32 {
            let v = v.trim().trim_start_matches('v');
            v.split('.')
                .next()
                .and_then(|m| m.parse().ok())
                .unwrap_or(0)
        };
        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
        let mut best: Option<(u32, PathBuf)> = None;
        for e in std::fs::read_dir(home.join(".nvm/versions/node"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let m = major(&e.file_name().to_string_lossy());
            let bin = e.path().join("bin/node");
            if m >= 26 && bin.exists() && best.as_ref().is_none_or(|(b, _)| m > *b) {
                best = Some((m, bin));
            }
        }
        if let Some((_, bin)) = best {
            return Some(bin);
        }
        let out = Command::new("node").arg("--version").output().ok()?;
        (major(&String::from_utf8_lossy(&out.stdout)) >= 26).then(|| "node".into())
    })
    .as_ref()
}

fn start() -> Result<Runner, Error> {
    let node = node().ok_or(Error::Missing)?;
    let mut child = Command::new(node)
        .arg(RUNNER)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| Error::Broken(format!("{}: {e}", node.display())))?;
    Ok(Runner {
        stdin: child.stdin.take().unwrap(),
        stdout: BufReader::new(child.stdout.take().unwrap()),
        child,
        served: 0,
    })
}

/// A JSON string's text.
fn unquote(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.trim().trim_matches('"').chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                out.push(c.unwrap_or('\u{fffd}'));
            }
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

/// Runs the case `request`, one line of JSON.
pub fn run(request: &str) -> Result<(), Error> {
    thread_local! {
        static RUNNER: RefCell<Option<Runner>> = const { RefCell::new(None) };
    }
    RUNNER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_none_or(|r| r.served >= CASES) {
            *slot = Some(start()?);
        }
        let runner = slot.as_mut().unwrap();
        runner.served += 1;
        let mut line = String::new();
        let answered = writeln!(runner.stdin, "{request}")
            .and_then(|()| runner.stdin.flush())
            .and_then(|()| runner.stdout.read_line(&mut line));
        match (answered, line.trim_end()) {
            (Ok(_), "ok") => Ok(()),
            (Ok(_), l) if l.starts_with("fail ") => Err(Error::Failed(unquote(&l[5..]))),
            (r, l) => {
                *slot = None;
                Err(Error::Broken(format!("the runner answered {l:?} ({r:?})")))
            }
        }
    })
}
