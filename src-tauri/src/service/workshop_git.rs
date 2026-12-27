//! The system `git` for the workshop (plans/addon_workshop/plan.md §9, impl.md §4): init, status, commit, push, pull,
//! log, clone of the repo of an addon. Only the card of the addon goes into git (D2): `git add` takes explicit paths of
//! the card, never `-A`.
//!
//! The safety rules:
//! - the GitHub token is never an argument (other processes see the arguments) and never written into `.git/config`:
//!   only the environment `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_0=http.https://github.com/.extraHeader` /
//!   `GIT_CONFIG_VALUE_0=Authorization: Basic base64(x-access-token:<token>)` (git >= 2.31);
//! - `-c credential.helper=` (no helper asks or stores anything), `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`;
//! - no console window on Windows (`CREATE_NO_WINDOW`);
//! - the arguments and the environment of git are never logged (only the name of the command).
//!
//! Blocking: the callers run it off the async runtime.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Serialize;

pub const ERR_GIT_MISSING: &str = "WORKSHOP_ERR_GIT_MISSING";
pub const ERR_GIT_OLD: &str = "WORKSHOP_ERR_GIT_OLD";
pub const ERR_GIT: &str = "WORKSHOP_ERR_GIT";
pub const ERR_GIT_TIMEOUT: &str = "WORKSHOP_ERR_GIT_TIMEOUT";
pub const ERR_DIRTY: &str = "WORKSHOP_ERR_DIRTY";
pub const ERR_PULL_CONFLICT: &str = "WORKSHOP_ERR_PULL_CONFLICT";
pub const ERR_NO_REMOTE: &str = "WORKSHOP_ERR_NO_REMOTE";
pub const ERR_EMPTY_MESSAGE: &str = "WORKSHOP_ERR_EMPTY_MESSAGE";
pub const ERR_PRIVATE_HISTORY: &str = "WORKSHOP_ERR_PRIVATE_HISTORY";

/// `GIT_CONFIG_COUNT` (the token in the environment) needs git 2.31.
pub const MIN_VERSION: (u32, u32) = (2, 31);
/// The header the token goes in (for github.com only).
const EXTRA_HEADER_KEY: &str = "http.https://github.com/.extraHeader";
/// A local command; a network one (clone, push, pull, fetch).
const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);

fn gerr(code: &str, detail: impl std::fmt::Display) -> String {
  let detail = detail.to_string();
  if detail.is_empty() { code.to_string() } else { format!("{}: {}", code, detail) }
}

// ---------------------------------------------------------------------------------------------------------------------
// The environment and the arguments (pure: the tests check that the token never reaches the arguments)

/// `git version 2.51.0.windows.2` -> (2, 51, 0).
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
  let rest = text.trim().strip_prefix("git version ")?;
  let mut parts = rest.split(|c: char| !c.is_ascii_digit());
  let major = parts.next()?.parse().ok()?;
  let minor = parts.next()?.parse().ok()?;
  let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
  Some((major, minor, patch))
}

pub fn version_ok(v: (u32, u32, u32)) -> bool {
  (v.0, v.1) >= MIN_VERSION
}

/// The value of the header: `Authorization: Basic base64(x-access-token:<token>)`.
pub fn auth_header(token: &str) -> String {
  let basic = base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{}", token));
  format!("Authorization: Basic {}", basic)
}

/// The environment of every git command: no prompt of any kind; the token, when given, only here.
pub fn git_env(token: Option<&str>) -> Vec<(String, String)> {
  let mut env = vec![
    ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
    ("GCM_INTERACTIVE".to_string(), "never".to_string()),
    // An askpass program would show a window
    ("GIT_ASKPASS".to_string(), String::new()),
    ("SSH_ASKPASS".to_string(), String::new()),
    // The messages of git in English: the launcher reads some of them
    ("LC_ALL".to_string(), "C".to_string()),
  ];
  if let Some(token) = token.filter(|t| !t.is_empty()) {
    env.push(("GIT_CONFIG_COUNT".to_string(), "1".to_string()));
    env.push(("GIT_CONFIG_KEY_0".to_string(), EXTRA_HEADER_KEY.to_string()));
    env.push(("GIT_CONFIG_VALUE_0".to_string(), auth_header(token)));
  }
  env
}

/// The arguments before the command: no credential helper, the paths as they are, a stalled transfer cut.
pub fn base_args() -> Vec<String> {
  // `commit.gpgsign=false`: a pinentry without a terminal would block the commit until the timeout
  [
    "-c",
    "credential.helper=",
    "-c",
    "core.quotepath=off",
    "-c",
    "http.lowSpeedLimit=1000",
    "-c",
    "http.lowSpeedTime=60",
    "-c",
    "commit.gpgsign=false",
  ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The whole argument list of a command.
pub fn full_args(args: &[&str]) -> Vec<String> {
  let mut out = base_args();
  out.extend(args.iter().map(|a| a.to_string()));
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// Running git

#[derive(Debug, Clone)]
pub struct Output {
  pub code: Option<i32>,
  pub stdout: String,
  pub stderr: String,
}

impl Output {
  pub fn ok(&self) -> bool {
    self.code == Some(0)
  }
}

/// The git to run. A GUI app on macOS does not get the PATH of the shell, and `/usr/bin/git` there is a stub that opens
/// the installer of the Command Line Tools on every call while they are missing: the known locations go first, the
/// stub only when the tools are installed (else a path that does not exist: "no git").
fn git_exe() -> PathBuf {
  static EXE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
  EXE.get_or_init(find_git).clone()
}

#[cfg(target_os = "macos")]
fn find_git() -> PathBuf {
  for p in ["/opt/homebrew/bin/git", "/usr/local/bin/git", "/Library/Developer/CommandLineTools/usr/bin/git"] {
    if Path::new(p).is_file() {
      return PathBuf::from(p);
    }
  }
  let tools = Command::new("/usr/bin/xcode-select").arg("-p").stdout(Stdio::null()).stderr(Stdio::null()).status();
  if tools.is_ok_and(|s| s.success()) {
    PathBuf::from("/usr/bin/git")
  } else {
    PathBuf::from("/nonexistent/git")
  }
}

#[cfg(not(target_os = "macos"))]
fn find_git() -> PathBuf {
  PathBuf::from(if cfg!(windows) { "git.exe" } else { "git" })
}

/// Runs `git <base args> <args>` in `dir` (`None` — no folder). The token goes only into the environment.
pub fn run(dir: Option<&Path>, args: &[&str], token: Option<&str>, timeout: Duration) -> Result<Output, String> {
  let mut cmd = Command::new(git_exe());
  cmd.args(full_args(args));
  if let Some(dir) = dir {
    cmd.current_dir(dir);
    // The folder of an addon without its own `.git` must never reach the repo of a parent folder
    if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
      cmd.env("GIT_CEILING_DIRECTORIES", parent);
    }
  }
  for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
    cmd.env_remove(key);
  }
  // A token of the environment of the launcher must not leak into a command without one
  for key in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_0", "GIT_CONFIG_PARAMETERS"] {
    cmd.env_remove(key);
  }
  for (k, v) in git_env(token) {
    cmd.env(k, v);
  }
  cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
  }
  let command = args.first().copied().unwrap_or("");
  let mut child = cmd.spawn().map_err(|e| {
    if e.kind() == std::io::ErrorKind::NotFound { gerr(ERR_GIT_MISSING, "") } else { gerr(ERR_GIT, format!("git {}: {}", command, e)) }
  })?;
  let mut out_pipe = child.stdout.take().expect("piped");
  let mut err_pipe = child.stderr.take().expect("piped");
  let out_reader = std::thread::spawn(move || {
    let mut buf = Vec::new();
    let _ = out_pipe.read_to_end(&mut buf);
    buf
  });
  let err_reader = std::thread::spawn(move || {
    let mut buf = Vec::new();
    let _ = err_pipe.read_to_end(&mut buf);
    buf
  });
  let started = Instant::now();
  let status = loop {
    match child.try_wait() {
      Ok(Some(status)) => break status,
      Ok(None) if started.elapsed() > timeout => {
        let _ = child.kill();
        let _ = child.wait();
        log::warn!("workshop: git {} took more than {} s, stopped", command, timeout.as_secs());
        return Err(gerr(ERR_GIT_TIMEOUT, format!("git {}", command)));
      }
      Ok(None) => std::thread::sleep(Duration::from_millis(30)),
      Err(e) => return Err(gerr(ERR_GIT, format!("git {}: {}", command, e))),
    }
  };
  let stdout = String::from_utf8_lossy(&out_reader.join().unwrap_or_default()).into_owned();
  let stderr = String::from_utf8_lossy(&err_reader.join().unwrap_or_default()).into_owned();
  Ok(Output { code: status.code(), stdout, stderr })
}

/// `run` that fails on a non-zero exit with the start of stderr (never the arguments).
pub fn run_ok(dir: Option<&Path>, args: &[&str], token: Option<&str>, timeout: Duration) -> Result<Output, String> {
  let out = run(dir, args, token, timeout)?;
  if out.ok() {
    return Ok(out);
  }
  let command = args.first().copied().unwrap_or("");
  let detail: String = out.stderr.trim().chars().take(400).collect::<String>().replace(['\r', '\n'], " ");
  log::info!("workshop: git {} failed ({:?})", command, out.code);
  Err(gerr(ERR_GIT, format!("git {}: {}", command, detail)))
}

/// The version of the git in PATH (`None` — no git).
pub fn version() -> Option<(String, (u32, u32, u32))> {
  let out = run(None, &["--version"], None, LOCAL_TIMEOUT).ok()?;
  let text = out.stdout.trim().to_string();
  let v = parse_version(&text)?;
  Some((text.trim_start_matches("git version ").to_string(), v))
}

/// git exists and is new enough for a push / pull with the token.
pub fn require_network_git() -> Result<(), String> {
  match version() {
    None => Err(gerr(ERR_GIT_MISSING, "")),
    Some((text, v)) if !version_ok(v) => Err(gerr(ERR_GIT_OLD, text)),
    Some(_) => Ok(()),
  }
}

/// `git config --global user.name / user.email`.
pub fn identity() -> (Option<String>, Option<String>) {
  let get = |key: &str| {
    run(None, &["config", "--global", "--get", key], None, LOCAL_TIMEOUT)
      .ok()
      .filter(|o| o.ok())
      .map(|o| o.stdout.trim().to_string())
      .filter(|v| !v.is_empty())
  };
  (get("user.name"), get("user.email"))
}

pub fn set_identity(name: &str, email: &str) -> Result<(), String> {
  run_ok(None, &["config", "--global", "user.name", name], None, LOCAL_TIMEOUT)?;
  run_ok(None, &["config", "--global", "user.email", email], None, LOCAL_TIMEOUT)?;
  Ok(())
}

pub fn has_git_dir(dir: &Path) -> bool {
  dir.join(".git").exists()
}

// ---------------------------------------------------------------------------------------------------------------------
// The card (D2)

/// A path of the card of the addon (posix, relative to its folder): `addon.ltx`, `catalog/**`, `README*`, `LICENSE*`
/// at the root, `.github/**`, `.gitignore`, `.gitattributes`. Nothing else is ever added to git.
pub fn is_card_path(path: &str) -> bool {
  let path = path.trim_start_matches("./");
  if path.is_empty() || path.split('/').any(|p| p == ".." || p.is_empty()) {
    return false;
  }
  let (top, rest) = path.split_once('/').unwrap_or((path, ""));
  let low = top.to_ascii_lowercase();
  if rest.is_empty() {
    return low == "addon.ltx" || low == ".gitignore" || low == ".gitattributes" || low.starts_with("readme") || low.starts_with("license");
  }
  low == "catalog" || low == ".github"
}

/// The files of the card of `dir` on disk (posix paths).
pub fn card_files(dir: &Path) -> Vec<String> {
  let mut out = Vec::new();
  let Ok(read) = std::fs::read_dir(dir) else { return out };
  for entry in read.flatten() {
    let name = entry.file_name().to_string_lossy().into_owned();
    let Ok(ft) = entry.file_type() else { continue };
    if ft.is_file() && is_card_path(&name) {
      out.push(name);
    } else if ft.is_dir() && (name.eq_ignore_ascii_case("catalog") || name.eq_ignore_ascii_case(".github")) {
      for sub in walkdir::WalkDir::new(entry.path()).follow_links(false).into_iter().flatten() {
        if sub.file_type().is_file() {
          if let Ok(rel) = sub.path().strip_prefix(dir) {
            out.push(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
          }
        }
      }
    }
  }
  out.sort();
  out
}

// ---------------------------------------------------------------------------------------------------------------------
// Status

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GitState {
  pub has_git: bool,
  pub branch: Option<String>,
  pub remote: Option<String>,
  /// The changed files of the card (not committed or not added); the files of the addon are never in git.
  pub dirty: Vec<String>,
  pub ahead: u32,
  pub behind: u32,
}

/// What `git status --porcelain=v2 -b` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Porcelain {
  pub branch: Option<String>,
  pub upstream: Option<String>,
  pub ahead: u32,
  pub behind: u32,
  pub changed: Vec<String>,
}

pub fn parse_porcelain(text: &str) -> Porcelain {
  let mut p = Porcelain::default();
  for line in text.lines() {
    if let Some(head) = line.strip_prefix("# branch.head ") {
      p.branch = Some(head.trim().to_string()).filter(|h| h != "(detached)");
    } else if let Some(up) = line.strip_prefix("# branch.upstream ") {
      p.upstream = Some(up.trim().to_string());
    } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
      for part in ab.split_whitespace() {
        if let Some(n) = part.strip_prefix('+') {
          p.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix('-') {
          p.behind = n.parse().unwrap_or(0);
        }
      }
    } else {
      // "1 XY sub mH mI mW hH hI path", "2 ... Xscore path\torig", "u ... path", "? path"
      let fields_before = match line.chars().next() {
        Some('1') => 8,
        Some('2') => 9,
        Some('u') => 10,
        Some('?') => 1,
        _ => continue,
      };
      let mut rest = line;
      for _ in 0..fields_before {
        match rest.find(' ') {
          Some(i) => rest = &rest[i + 1..],
          None => {
            rest = "";
            break;
          }
        }
      }
      let path = rest.split('\t').next().unwrap_or("").trim_end_matches('/');
      if !path.is_empty() {
        p.changed.push(path.to_string());
      }
    }
  }
  p
}

/// `https://user:secret@github.com/o/r.git` -> `https://github.com/o/r.git`: a remote is shown and stored without
/// credentials someone put into it.
pub fn strip_credentials(url: &str) -> String {
  if let Some((scheme, rest)) = url.split_once("://") {
    if let Some(at) = rest.find('@') {
      if rest[..at].find('/').is_none() {
        return format!("{}://{}", scheme, &rest[at + 1..]);
      }
    }
  }
  url.to_string()
}

pub fn remote_url(dir: &Path) -> Option<String> {
  if !has_git_dir(dir) {
    return None;
  }
  run(Some(dir), &["remote", "get-url", "origin"], None, LOCAL_TIMEOUT)
    .ok()
    .filter(|o| o.ok())
    .map(|o| strip_credentials(o.stdout.trim()))
    .filter(|u| !u.is_empty())
}

fn porcelain(dir: &Path) -> Result<Porcelain, String> {
  // Only the paths of the card (`is_card_path`): an imported folder without the whitelist `.gitignore` would make git
  // walk the whole `gamedata` on every list
  let args = [
    "status",
    "--porcelain=v2",
    "-b",
    "--untracked-files=all",
    "--",
    ":(icase)addon.ltx",
    ":(icase)catalog",
    ":(icase).github",
    ":(icase).gitignore",
    ":(icase).gitattributes",
    ":(glob,icase)readme*",
    ":(glob,icase)license*",
  ];
  let out = run_ok(Some(dir), &args, None, LOCAL_TIMEOUT)?;
  Ok(parse_porcelain(&out.stdout))
}

/// The state of the repo of `dir`. `fetch` — ask the remote first (the ahead / behind of now; a failure is ignored).
pub fn status(dir: &Path, fetch: bool, token: Option<&str>) -> Result<GitState, String> {
  if !has_git_dir(dir) {
    return Ok(GitState::default());
  }
  let remote = remote_url(dir);
  if fetch && remote.is_some() && version().is_some_and(|(_, v)| version_ok(v)) {
    if let Err(e) = run_ok(Some(dir), &["fetch", "--quiet", "origin"], token, NETWORK_TIMEOUT) {
      log::info!("workshop: fetch skipped: {}", e);
    }
  }
  let p = porcelain(dir)?;
  // No upstream yet (a push failed after the remote was set): every commit is still to be sent
  let ahead = if p.upstream.is_none() && remote.is_some() { count_head(dir) } else { p.ahead };
  Ok(GitState {
    has_git: true,
    branch: p.branch,
    remote,
    dirty: p.changed.into_iter().filter(|c| is_card_path(c)).collect(),
    ahead,
    behind: p.behind,
  })
}

fn count_head(dir: &Path) -> u32 {
  run(Some(dir), &["rev-list", "--count", "HEAD"], None, LOCAL_TIMEOUT)
    .ok()
    .filter(|o| o.ok())
    .and_then(|o| o.stdout.trim().parse().ok())
    .unwrap_or(0)
}

/// Commits that are not on the remote: ahead of the upstream, or every commit while no upstream is set (with a remote).
pub fn unpushed(dir: &Path) -> Result<u32, String> {
  if !has_git_dir(dir) {
    return Ok(0);
  }
  let p = porcelain(dir)?;
  if p.upstream.is_some() {
    return Ok(p.ahead);
  }
  if remote_url(dir).is_none() {
    return Ok(0);
  }
  Ok(count_head(dir))
}

// ---------------------------------------------------------------------------------------------------------------------
// Changing the repo

/// `git init` with the branch `main` (also for git before 2.28, without `init -b`).
pub fn init(dir: &Path) -> Result<(), String> {
  run_ok(Some(dir), &["init", "--quiet"], None, LOCAL_TIMEOUT)?;
  run_ok(Some(dir), &["symbolic-ref", "HEAD", "refs/heads/main"], None, LOCAL_TIMEOUT)?;
  Ok(())
}

/// Adds `paths` (explicit paths of the card only) and commits exactly them. `Ok(false)` — nothing to commit.
pub fn commit_paths(dir: &Path, paths: &[String], message: &str) -> Result<bool, String> {
  let message = message.trim();
  if message.is_empty() {
    return Err(gerr(ERR_EMPTY_MESSAGE, ""));
  }
  let paths: Vec<&str> = paths.iter().map(String::as_str).filter(|p| is_card_path(p)).collect();
  if paths.is_empty() {
    return Ok(false);
  }
  // Reject new/changed PNGs even in older repos without the updated .gitignore. Deletions must still be committed.
  for path in &paths {
    if path.to_ascii_lowercase().ends_with(".png") && dir.join(path).exists() {
      return Err(gerr(super::workshop::ERR_IMAGE, path));
    }
  }
  // A path gone from the disk is added only when git knows it (its removal); `git add` refuses an unknown one
  let mut ls = vec!["ls-files", "--"];
  ls.extend(paths.iter().copied());
  let tracked: Vec<String> = run_ok(Some(dir), &ls, None, LOCAL_TIMEOUT)?.stdout.lines().map(|l| l.trim().to_string()).collect();
  let paths: Vec<&str> = paths.into_iter().filter(|p| dir.join(p).exists() || tracked.iter().any(|t| t == p)).collect();
  if paths.is_empty() {
    return Ok(false);
  }
  let mut add = vec!["add", "--"];
  add.extend(paths.iter().copied());
  run_ok(Some(dir), &add, None, LOCAL_TIMEOUT)?;
  // Anything of these paths staged? (exit 1 — yes)
  let mut check = vec!["diff", "--cached", "--quiet", "--"];
  check.extend(paths.iter().copied());
  let staged = run(Some(dir), &check, None, LOCAL_TIMEOUT)?;
  if staged.ok() {
    return Ok(false);
  }
  let mut commit = vec!["commit", "--quiet", "-m", message, "--"];
  commit.extend(paths.iter().copied());
  run_ok(Some(dir), &commit, None, LOCAL_TIMEOUT)?;
  Ok(true)
}

/// The changed paths of the card, as status names them (deleted ones too).
pub fn card_paths_to_commit(dir: &Path) -> Result<Vec<String>, String> {
  let p = porcelain(dir)?;
  let mut paths: Vec<String> = p.changed.into_iter().filter(|c| is_card_path(c)).collect();
  paths.sort();
  paths.dedup();
  Ok(paths)
}

/// Check every outgoing commit, including roots, merges, and paths deleted or renamed before HEAD.
/// Only exclude history the destination branch actually has. A local tracking ref can be stale or
/// belong to another remote after an import. NUL separation keeps spaces and newlines in filenames.
pub fn check_card_history(dir: &Path, tip: &str, base: Option<&str>) -> Result<(), String> {
  let exclude = base.map(|sha| format!("^{}", sha));
  let mut args = vec![
    "--no-replace-objects", "log", "--format=", "--name-only", "-z", "--root", "-m", "--full-history",
    "--no-renames", "--no-notes", "--no-color", "--no-show-signature", tip,
  ];
  if let Some(ref rev) = exclude {
    args.push(rev);
  }
  args.push("--");
  let out = run_ok(Some(dir), &args, None, LOCAL_TIMEOUT)?;
  if let Some(path) = out.stdout.split('\0').find(|p| !p.is_empty() && !is_card_path(p)) {
    return Err(gerr(ERR_PRIVATE_HISTORY, path));
  }
  Ok(())
}

/// Push the exact commit checked above, even if an external editor moves HEAD during the check.
pub fn push(dir: &Path, token: Option<&str>) -> Result<(), String> {
  require_network_git()?;
  if !has_git_dir(dir) || remote_url(dir).is_none() {
    return Err(gerr(ERR_NO_REMOTE, ""));
  }
  let branch = run_ok(Some(dir), &["symbolic-ref", "--short", "HEAD"], None, LOCAL_TIMEOUT)?.stdout.trim().to_string();
  let dest = format!("refs/heads/{}", branch);
  let tip = run_ok(Some(dir), &["rev-parse", "--verify", &dest], None, LOCAL_TIMEOUT)?.stdout.trim().to_string();
  let fetch_url = run_ok(Some(dir), &["remote", "get-url", "origin"], None, LOCAL_TIMEOUT)?;
  let push_urls = run_ok(Some(dir), &["remote", "get-url", "--push", "--all", "origin"], None, LOCAL_TIMEOUT)?;
  if push_urls.stdout != fetch_url.stdout {
    return Err(gerr(ERR_GIT, "origin: push URL != fetch URL"));
  }
  let remote = run_ok(Some(dir), &["ls-remote", "--refs", "origin", &dest], token, NETWORK_TIMEOUT)?;
  let base = remote.stdout.lines().filter_map(|line| line.split_once('\t')).find(|(_, r)| *r == dest).map(|(sha, _)| sha);
  check_card_history(dir, &tip, base)?;
  let spec = format!("{}:{}", tip, dest);
  run_ok(Some(dir), &["push", "--quiet", "--no-follow-tags", "--recurse-submodules=no", "origin", &spec], token, NETWORK_TIMEOUT)?;
  // An explicit SHA as source does not let push -u infer the local branch.
  run_ok(Some(dir), &["branch", &format!("--set-upstream-to=origin/{}", branch), "--", &branch], None, LOCAL_TIMEOUT)?;
  Ok(())
}

/// `git pull --rebase` on a clean card (F5); a conflict is rolled back (`WORKSHOP_ERR_PULL_CONFLICT`).
pub fn pull(dir: &Path, token: Option<&str>) -> Result<(), String> {
  require_network_git()?;
  if remote_url(dir).is_none() {
    return Err(gerr(ERR_NO_REMOTE, ""));
  }
  let p = porcelain(dir)?;
  let dirty: Vec<String> = p.changed.iter().filter(|c| is_card_path(c)).cloned().collect();
  if !dirty.is_empty() {
    return Err(gerr(ERR_DIRTY, dirty.join(", ")));
  }
  let branch = p.branch.clone().unwrap_or_else(|| "main".to_string());
  let args: Vec<&str> = if p.upstream.is_some() {
    vec!["pull", "--quiet", "--rebase"]
  } else {
    vec!["pull", "--quiet", "--rebase", "origin", branch.as_str()]
  };
  let out = run(Some(dir), &args, token, NETWORK_TIMEOUT)?;
  if out.ok() {
    return Ok(());
  }
  let rebasing = dir.join(".git").join("rebase-merge").exists() || dir.join(".git").join("rebase-apply").exists();
  if rebasing {
    let _ = run(Some(dir), &["rebase", "--abort"], None, LOCAL_TIMEOUT);
    return Err(gerr(ERR_PULL_CONFLICT, out.stderr.trim().chars().take(300).collect::<String>()));
  }
  Err(gerr(ERR_GIT, format!("git pull: {}", out.stderr.trim().chars().take(400).collect::<String>().replace(['\r', '\n'], " "))))
}

/// `git clone` of a public repo of GitHub into `dest` (a new folder).
pub fn clone(url: &str, dest: &Path, token: Option<&str>) -> Result<(), String> {
  require_network_git()?;
  let dest_text = dest.to_string_lossy().into_owned();
  run_ok(None, &["clone", "--quiet", url, &dest_text], token, NETWORK_TIMEOUT)?;
  Ok(())
}

pub fn set_remote(dir: &Path, url: &str) -> Result<(), String> {
  if remote_url(dir).is_some() {
    run_ok(Some(dir), &["remote", "set-url", "origin", url], None, LOCAL_TIMEOUT)?;
  } else {
    run_ok(Some(dir), &["remote", "add", "origin", url], None, LOCAL_TIMEOUT)?;
  }
  Ok(())
}

pub fn head(dir: &Path) -> Option<String> {
  run(Some(dir), &["rev-parse", "HEAD"], None, LOCAL_TIMEOUT).ok().filter(|o| o.ok()).map(|o| o.stdout.trim().to_string())
}

/// Read the blob at the exact commit returned by `log`, irrespective of the index and the current branch.
pub fn manifest_at(dir: &Path, commit: &str) -> Result<String, String> {
  if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
    return Err(gerr(ERR_GIT, "invalid commit id"));
  }
  Ok(run_ok(Some(dir), &["--no-replace-objects", "cat-file", "blob", &format!("{}:addon.ltx", commit)], None, LOCAL_TIMEOUT)?.stdout)
}

// ---------------------------------------------------------------------------------------------------------------------
// The history

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Commit {
  pub hash: String,
  pub message: String,
  pub author: String,
  pub date: String,
  pub pushed: bool,
}

/// `git log --format=%H<US>%s<US>%an<US>%aI<RS>` -> the commits.
pub fn parse_log(text: &str, unpushed: &[String]) -> Vec<Commit> {
  text
    .split('\u{1e}')
    .filter_map(|record| {
      let record = record.trim_matches(['\r', '\n']);
      if record.is_empty() {
        return None;
      }
      let mut f = record.split('\u{1f}');
      let hash = f.next()?.trim().to_string();
      let message = f.next().unwrap_or("").to_string();
      let author = f.next().unwrap_or("").to_string();
      let date = f.next().unwrap_or("").trim().to_string();
      let pushed = !unpushed.iter().any(|u| *u == hash);
      Some(Commit { hash, message, author, date, pushed })
    })
    .collect()
}

pub fn log(dir: &Path, limit: u32) -> Result<Vec<Commit>, String> {
  if !has_git_dir(dir) || head(dir).is_none() {
    return Ok(Vec::new());
  }
  let limit = limit.clamp(1, 200).to_string();
  let out = run_ok(Some(dir), &["log", "-n", &limit, "--format=%H%x1f%s%x1f%an%x1f%aI%x1e"], None, LOCAL_TIMEOUT)?;
  let p = porcelain(dir)?;
  let unpushed: Vec<String> = if p.upstream.is_some() {
    run(Some(dir), &["rev-list", "@{u}..HEAD"], None, LOCAL_TIMEOUT)
      .ok()
      .filter(|o| o.ok())
      .map(|o| o.stdout.lines().map(|l| l.trim().to_string()).collect())
      .unwrap_or_default()
  } else {
    // No upstream: nothing was pushed from here
    run(Some(dir), &["rev-list", "HEAD"], None, LOCAL_TIMEOUT)
      .ok()
      .filter(|o| o.ok())
      .map(|o| o.stdout.lines().map(|l| l.trim().to_string()).collect())
      .unwrap_or_default()
  };
  Ok(parse_log(&out.stdout, &unpushed))
}
