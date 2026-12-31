//! Developer-only game snapshots. Pack produces a private, content-addressed job.
//! Only a completed game upload makes that job eligible for publication.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};
use tauri::{Emitter, Manager};

const WORKER: &str = include_str!("pack_snapshot.py");
pub const MARKER: &str = "gamedata/configs/gw_release.ltx";
const STATUS: &str = "game-snapshot-changed";
static ACTIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub struct Request {
  pub tag: String,
  /// For a patch this is the complete game folder, never the collected delta.
  pub base: Option<PathBuf>,
}

pub struct Plan {
  tag: String,
  gamedata: PathBuf,
  files: BTreeMap<String, (PathBuf, Option<String>)>,
}

fn relative(path: &Path) -> Option<String> {
  let key = path.to_str()?.replace('\\', "/").to_ascii_lowercase();
  key.strip_prefix("gamedata/").map(str::to_owned)
}

pub fn dev_channel(name: &str) -> bool {
  name.split_whitespace().collect::<Vec<_>>().join("-").eq_ignore_ascii_case("Global-War-Dev")
}

pub fn dev_build(tag: &str) -> bool {
  tag.len() == 24 && chrono::NaiveDateTime::parse_from_str(tag, "%Y.%m.%d-Dev.%H%M%S%3f")
    .is_ok_and(|dt| dt.format("%Y.%m.%d-Dev.%H%M%S%3f").to_string() == tag)
}

pub fn new_dev_build() -> String {
  use std::sync::atomic::{AtomicI64, Ordering};
  static LAST: AtomicI64 = AtomicI64::new(0);
  let now = chrono::Utc::now().timestamp_millis();
  let next = |last: i64| now.max(last + 1);
  let last = LAST.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(next(n))).unwrap();
  chrono::DateTime::from_timestamp_millis(next(last)).unwrap().format("%Y.%m.%d-Dev.%H%M%S%3f").to_string()
}

pub fn installed_dev(root: &std::path::Path) -> Option<String> {
  let text = std::fs::read_to_string(root.join(MARKER)).ok()?;
  let mut release = false;
  for line in text.lines().map(str::trim) {
    if line.starts_with('[') { release = line == "[release]"; }
    if release {
      if let Some((key, value)) = line.split_once('=') {
        if key.trim() == "tag" && dev_build(value.trim()) { return Some(value.trim().to_owned()); }
      }
    }
  }
  None
}

pub fn validate_tag(tag: &str) -> Result<(), String> {
  let re = regex::Regex::new(r"^[vV]?([0-9]+(?:\.[0-9]+)*)(?:-([A-Za-z0-9.]+))?$").unwrap();
  let ok = re.captures(tag).is_some_and(|m| {
    let suffix = m.get(2).map(|s| s.as_str().to_ascii_lowercase()).unwrap_or_default();
    let patch = suffix.strip_prefix("patch").unwrap_or("");
    m[1].split('.').all(|n| n.parse::<u32>().is_ok())
      && (patch.is_empty() || !patch.bytes().all(|b| b.is_ascii_digit()) || patch.parse::<u32>().is_ok())
  });
  if !ok || tag.len() > 64 || tag.contains("..") || tag.ends_with('.') {
    return Err("SNAPSHOT_INVALID_TAG".into());
  }
  Ok(())
}

impl Plan {
  pub fn new(tag: String, game: &Path) -> Result<Self, String> {
    validate_tag(&tag)?;
    let gamedata = game.join("gamedata");
    if !gamedata.join("configs/system.ltx").is_file() || !gamedata.join("scripts").is_dir() {
      return Err("SNAPSHOT_FULL_GAME_REQUIRED".into());
    }
    Ok(Self {
      tag,
      gamedata,
      files: BTreeMap::new(),
    })
  }

  pub fn marker(&self) -> String {
    format!("[release]\ntag = {}\n", self.tag)
  }

  pub fn base_file(&mut self, rel: &Path, path: PathBuf) -> Result<(), String> {
    if let Some(key) = relative(rel) {
      if self.files.insert(key, (path, None)).is_some() {
        return Err(format!("Duplicate gamedata path: {}", rel.display()));
      }
    }
    Ok(())
  }

  pub fn delete(&mut self, rel: &str) {
    if let Some(key) = relative(Path::new(rel)) {
      self.files.remove(&key);
    }
  }

  /// Hash the bytes already being compressed. Unchanged files of a patch
  /// are hashed separately by the catalog builder.
  pub fn copy(&mut self, rel: &Path, path: &Path, reader: &mut dyn Read, zip: &mut impl Write) -> Result<u64, String> {
    if let Some(key) = relative(rel) {
      let mut writer = HashWriter {
        out: zip,
        hash: Sha256::new(),
      };
      let count = io::copy(reader, &mut writer).map_err(|e| e.to_string())?;
      let old = self
        .files
        .insert(key, (path.to_path_buf(), Some(format!("{:x}", writer.hash.finalize()))));
      if matches!(old, Some((_, Some(_)))) {
        return Err(format!("Duplicate packed path: {}", rel.display()));
      }
      Ok(count)
    } else {
      io::copy(reader, zip).map_err(|e| e.to_string())
    }
  }

  pub fn build(self, root: &Path, manifest: &str, token: &str) -> Result<(), String> {
    if !self.files.contains_key("configs/system.ltx") || !self.files.keys().any(|k| k.starts_with("scripts/")) {
      return Err("SNAPSHOT_FULL_GAME_REQUIRED".into());
    }
    let marker = self.marker();
    let files: Vec<_> = self.files.into_iter().map(|(key, (path, hash))| (key, path, hash)).collect();
    worker(
      root,
      &serde_json::json!({
        "action": "build", "github_token": token, "id": job_id(manifest), "root": root,
        "tag": self.tag, "gamedata": self.gamedata, "marker": marker, "files": files
      }),
    )
  }
}

struct HashWriter<'a, W> {
  out: &'a mut W,
  hash: Sha256,
}

impl<W: Write> Write for HashWriter<'_, W> {
  fn write(&mut self, data: &[u8]) -> io::Result<usize> {
    let n = self.out.write(data)?;
    self.hash.update(&data[..n]);
    Ok(n)
  }
  fn flush(&mut self) -> io::Result<()> {
    self.out.flush()
  }
}

pub(crate) fn job_id(manifest: &str) -> String {
  format!("{:x}", Sha256::digest(manifest.as_bytes()))
}

pub fn root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
  Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("pack-snapshots"))
}

// Both callers run inside spawn_blocking. Release the service guard before
// starting Python, which can run for the duration of a complete upload.
pub(crate) fn github_token_blocking(app: &tauri::AppHandle) -> String {
  app.try_state::<std::sync::Arc<tokio::sync::Mutex<crate::service::main::Service>>>()
    .and_then(|state| state.blocking_lock().api_client.get_provider(crate::consts::GITHUB_PID).ok().map(|api| api.get_token()))
    .unwrap_or_default()
}

pub fn check_setup(root: &Path, token: &str) -> Result<(), String> {
  worker(root, &serde_json::json!({"action": "check", "root": root, "github_token": token}))
}

fn worker(root: &Path, request: &serde_json::Value) -> Result<(), String> {
  fs::create_dir_all(root).map_err(|e| e.to_string())?;
  let candidates = if cfg!(windows) {
    ["py", "python", "python3"]
  } else {
    ["python3", "python", "py"]
  };
  for program in candidates {
    let mut cmd = Command::new(program);
    if program == "py" {
      cmd.arg("-3");
    }
    #[cfg(windows)]
    {
      use std::os::windows::process::CommandExt;
      cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd
      .args(["-I", "-B", "-X", "utf8", "-c", WORKER])
      .stdin(Stdio::piped())
      .stderr(Stdio::piped())
      .stdout(Stdio::null())
      .spawn()
    {
      Ok(child) => child,
      Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
      Err(e) => return Err(e.to_string()),
    };
    let written = {
      let mut input = io::BufWriter::new(child.stdin.take().unwrap());
      serde_json::to_writer(&mut input, request)
        .map_err(io::Error::other)
        .and_then(|_| input.flush())
    };
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
      let err = String::from_utf8_lossy(&output.stderr);
      let message = err.lines().last().unwrap_or("Python");
      if message == "SNAPSHOT_PYTHON_REQUIRED" {
        continue;
      }
      return Err(format!("SNAPSHOT_FAILED: {message}"));
    }
    return written.map_err(|e| e.to_string());
  }
  Err("SNAPSHOT_PYTHON_REQUIRED".into())
}

#[derive(Deserialize)]
struct Metadata {
  tag: String,
}

fn metadata(dir: &Path) -> Result<Metadata, String> {
  let bytes = fs::read(dir.join("snapshot.json")).map_err(|e| format!("SNAPSHOT_MISSING: {e}"))?;
  serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

pub fn prepared(app: &tauri::AppHandle, manifest: &str, tag: Option<&str>) -> Result<Option<String>, String> {
  let Some(tag) = tag else { return Ok(None) };
  validate_tag(tag)?;
  let id = job_id(manifest);
  let dir = root(app)?.join(&id);
  if metadata(&dir)?.tag != tag || !dir.join("base_snapshot.json.gz").is_file() || !dir.join("base_texts.tar.gz").is_file() {
    return Err("SNAPSHOT_MISSING".into());
  }
  Ok(Some(id))
}

#[derive(Serialize)]
pub struct Pending {
  id: String,
  tag: String,
  running: bool,
  error: String,
}

fn valid_id(id: &str) -> bool {
  id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

#[tauri::command]
pub fn pending_game_snapshots(app: tauri::AppHandle) -> Result<Vec<Pending>, String> {
  let path = root(&app)?;
  let mut out = vec![];
  if !path.exists() {
    return Ok(out);
  }
  for e in fs::read_dir(path).map_err(|e| e.to_string())?.flatten() {
    let id = e.file_name().to_string_lossy().into_owned();
    if valid_id(&id) && e.path().join("pending").is_file() {
      let running = crate::utils::locks::lock(&ACTIVE).contains(&id);
      let tag = metadata(&e.path())?.tag;
      let error = fs::read_to_string(e.path().join("pending")).unwrap_or_default();
      out.push(Pending { id, tag, running, error });
    }
  }
  Ok(out)
}

/// The source checkout may have advanced since packing. Tag precisely the
/// recorded commits, and only after both mirrors have published the base.
pub async fn tag_dev_base(app: &tauri::AppHandle, id: Option<&str>) -> Result<(), String> {
  let id = id.filter(|s| valid_id(s)).ok_or("SNAPSHOT_MISSING")?;
  let dir = root(app)?.join(id);
  let tag = metadata(&dir)?.tag;
  if !dev_build(&tag) { return Err("SNAPSHOT_INVALID_TAG".into()); }
  tokio::task::spawn_blocking(move || {
    let path = dir.join("dev-source.json");
    if !path.try_exists().map_err(|e| e.to_string())? { return Err("No source repositories recorded for this build".into()); }
    let (source, commits): (PathBuf, BTreeMap<String, String>) =
      serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let reports = crate::utils::patch_collect::tag_dev_repos(&source, &tag, &commits, &|_| {});
    let failures: Vec<_> = reports.iter().filter(|r| !r.pushed).map(|r| format!("{}: {:?}", r.repo_rel_path, r.message)).collect();
    if reports.len() != commits.len() || !failures.is_empty() { return Err(format!("{tag}: {}", failures.join(", "))); }
    Ok(())
  }).await.map_err(|e| e.to_string())?
}

pub fn uploaded(app: &tauri::AppHandle, id: Option<String>) -> Result<(), String> {
  let Some(id) = id else { return Ok(()) };
  let dir = root(app)?.join(&id);
  fs::write(dir.join("pending"), "").map_err(|e| e.to_string())?;
  retry_game_snapshot(app.clone(), id)
}

#[tauri::command]
pub fn retry_game_snapshot(app: tauri::AppHandle, id: String) -> Result<(), String> {
  let path = root(&app)?;
  let dir = path.join(&id);
  if !valid_id(&id) || !dir.join("pending").is_file() {
    return Err("SNAPSHOT_MISSING".into());
  }
  if !crate::utils::locks::lock(&ACTIVE).insert(id.clone()) {
    return Ok(());
  }
  let _ = app.emit(STATUS, ());
  tauri::async_runtime::spawn_blocking(move || {
    // Read the current credential on every retry. Only the private stdin
    // pipe carries it to the worker, never the job files or command line.
    let token = github_token_blocking(&app);
    let request = serde_json::json!({"action": "publish", "root": path, "id": id, "github_token": token});
    let result = worker(&path, &request).and_then(|_| fs::remove_file(dir.join("pending")).map_err(|e| e.to_string()));
    if let Err(e) = result {
      log::error!("Game snapshot {id}: {e}");
      let _ = fs::write(dir.join("pending"), e);
    } else {
      log::info!("Game snapshot {id} registered");
    }
    crate::utils::locks::lock(&ACTIVE).remove(&id);
    let _ = app.emit(STATUS, ());
  });
  Ok(())
}
