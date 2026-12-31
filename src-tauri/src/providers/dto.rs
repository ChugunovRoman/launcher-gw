use serde::{Deserialize, Serialize};

/// Blob download stream plus the byte offset the stream actually starts from.
/// Offset 0 means the server sent the full body. A server that ignores the
/// Range header answers 200 (not 206) — the caller must restart the file from
/// scratch instead of appending at the requested resume offset.
pub type BlobStreamWithOffset = (
  Box<dyn futures_util::Stream<Item = anyhow::Result<bytes::Bytes>> + Unpin + Send>,
  u64,
);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum ReleasePlatform {
  Windows,
  Linux,
  MacOS,
}

impl ReleasePlatform {
  /// Classify a launcher asset by the name it is published under.
  ///
  /// Accepts the binary file names (`Launcher.exe`, `Launcher`,
  /// `Launcher-macos`, `Launcher-macos-arm64`), the GitLab release-link labels
  /// (`Windows`, `Linux`, `MacOS`) and the lowercase index `platform` strings.
  /// Anything else returns None: the self-update replaces the RUNNING
  /// executable, so a stray release asset (checksum file, bundle, source
  /// archive) must never be mistaken for a platform binary.
  pub fn from_launcher_name(name: &str) -> Option<ReleasePlatform> {
    parse_launcher_asset(name).map(|(platform, _)| platform)
  }
}

/// Architecture a launcher binary is built for.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum LauncherArch {
  Arm64,
  X86_64,
}

impl LauncherArch {
  /// Architecture of the running launcher; None on targets we ship no
  /// per-architecture build for (an arch-agnostic asset is used instead).
  pub fn current() -> Option<LauncherArch> {
    if cfg!(target_arch = "aarch64") {
      Some(LauncherArch::Arm64)
    } else if cfg!(target_arch = "x86_64") {
      Some(LauncherArch::X86_64)
    } else {
      None
    }
  }

  pub fn parse(token: &str) -> Option<LauncherArch> {
    match token.to_ascii_lowercase().as_str() {
      "arm64" | "aarch64" => Some(LauncherArch::Arm64),
      "x86_64" | "x64" | "amd64" => Some(LauncherArch::X86_64),
      _ => None,
    }
  }
}

/// Classify a launcher asset by published name: its platform plus the
/// architecture the name carries (`Launcher-macos-arm64`, `Launcher-arm64.exe`,
/// `Launcher-arm64`), if any.
///
/// The bare Windows/Linux names (`Launcher.exe`, `Launcher`) are the x86_64
/// builds; `None` as the architecture is left for the platform labels
/// (`Windows`, `Linux`, `macos`) and for the universal `Launcher-macos`, which
/// runs on any architecture of its platform.
/// `None` as the whole result means the name is no launcher binary.
pub fn parse_launcher_asset(name: &str) -> Option<(ReleasePlatform, Option<LauncherArch>)> {
  let lower = name.to_ascii_lowercase();
  match lower.as_str() {
    // Bare binaries: the x86_64 build of the platform.
    "launcher.exe" => return Some((ReleasePlatform::Windows, Some(LauncherArch::X86_64))),
    "launcher" => return Some((ReleasePlatform::Linux, Some(LauncherArch::X86_64))),
    // Platform labels (GitLab release links, index `platform` strings) and the
    // universal macOS binary.
    "windows" => return Some((ReleasePlatform::Windows, None)),
    "linux" => return Some((ReleasePlatform::Linux, None)),
    "launcher-macos" | "macos" | "darwin" => return Some((ReleasePlatform::MacOS, None)),
    _ => {}
  }
  // Per-architecture builds: `<base>-<arch>` with an optional `.exe`:
  // `Launcher-arm64`, `Launcher-arm64.exe`, `Launcher-macos-arm64`.
  let (stem, suffix) = lower.rsplit_once('-')?;
  let (arch_token, extension) = match suffix.rsplit_once('.') {
    Some((arch, ext)) => (arch, Some(ext)),
    None => (suffix, None),
  };
  let arch = LauncherArch::parse(arch_token)?;
  match (stem, extension) {
    ("launcher", Some("exe")) => Some((ReleasePlatform::Windows, Some(arch))),
    ("launcher", None) => Some((ReleasePlatform::Linux, Some(arch))),
    ("launcher-macos" | "macos" | "darwin", None) => Some((ReleasePlatform::MacOS, Some(arch))),
    _ => None,
  }
}

#[derive(Serialize, Debug, Clone)]
pub struct ProviderStatus {
  pub available: bool,
  pub latency_ms: Option<u64>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Manifest {
  pub root_id: Option<u32>,
  pub max_size: u64,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Release {
  pub id: u32,
  pub name: String,
  pub path: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ReleaseAssetGit {
  pub name: String,
  pub platform: ReleasePlatform,
  pub size: u64,
  pub download_link: String,
}
#[derive(Deserialize, Debug, Clone)]
pub struct ReleaseGit {
  pub name: String,
  pub version: String,
  pub assets: Vec<ReleaseAssetGit>,
  /// Engine downloads of this release (the index `engine` section, plan §4.3).
  /// None on the API fallback path — engine assets require the static index.
  pub engine: Option<crate::service::index::EngineIndex>,
}

/// Asset attached to a release in a concrete repo (used for downloading
/// patch archives and manifest from updates repos).
#[derive(Deserialize, Debug, Clone, Serialize)]
pub struct RepoReleaseAsset {
  pub name: String,
  /// GitHub provides size; GitLab does not (None — must HEAD for size).
  #[serde(default)]
  pub size: Option<u64>,
  pub download_link: String,
  /// Digest from the same API response as size and URL. Internal only.
  #[serde(skip)]
  pub(crate) sha256: Option<String>,
}

/// Release of a concrete repo (used for patch chains in updates repos:
/// base_patch detection and release notes).
#[derive(Deserialize, Debug, Clone, Serialize)]
pub struct RepoReleaseInfo {
  pub tag_name: String,
  pub name: String,
  #[serde(default)]
  pub body: Option<String>,
  /// GitHub: date of the tagged commit (the same for all patches of an
  /// updates repo); GitLab: release creation date. Order by `release_date`.
  #[serde(default)]
  pub created_at: Option<String>,
  /// GitHub publication date; `None` on GitLab.
  #[serde(default)]
  pub published_at: Option<String>,
  #[serde(default)]
  pub assets: Vec<RepoReleaseAsset>,
}

impl RepoReleaseInfo {
  /// Date to order releases by (RFC 3339, compares as a string): the
  /// publication date when the provider has one, else `created_at`.
  pub fn release_date(&self) -> &str {
    self.published_at.as_deref().or(self.created_at.as_deref()).unwrap_or("")
  }
}

#[derive(Deserialize, Debug, Clone)]
pub struct Project {
  pub id: u32,
  pub name: String,
  pub path: String,
  pub ssh_remote_url: String,
  #[serde(default)]
  pub marked_for_deletion_on: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct TreeItem {
  pub id: String,
  #[serde(skip)]
  pub project_id: String,
  pub name: String,
  pub path: String,
  #[serde(rename = "type")]
  pub item_type: String, // "blob" или "tree"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRepoResponse {
  pub id: u32,
  pub name: String,
  pub path: String,
  pub ssh_url_to_repo: String,
  pub visibility: String,
  pub lfs_enabled: bool,
  pub namespace_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreategGroupResponse {
  pub id: u32,
  pub name: String,
  pub path: String,
  pub lfs_enabled: bool,
  pub parent_id: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Issue {
  pub title: String,
  pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateReleaseAsset {
  pub file_name: String,
  pub file_download_url: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateReleaseResponse {
  pub id: u32,
  pub upload_url: String,
}

/// Server-side hash of a released asset, as reported by the provider
/// (GitHub `digest`, GitLab `file_sha256`). `sha256 = None` when the provider
/// has no hash for the asset (e.g. GitHub assets uploaded before the
/// `digest` field existed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetSha256 {
  pub name: String,
  #[serde(default)]
  pub size: Option<u64>,
  #[serde(default)]
  pub sha256: Option<String>,
}

#[cfg(test)]
mod tests {
  use super::{parse_launcher_asset, LauncherArch, ReleasePlatform};

  /// The self-update replaces the running executable with the matched asset,
  /// so classification must be exact: known launcher names only, everything
  /// else None. A catch-all bucket would let a checksum or archive file
  /// shadow the real macOS binary in `find()`.
  #[test]
  fn launcher_name_classification_is_exact() {
    // Binary file names (GitHub release assets / index `name`).
    assert_eq!(ReleasePlatform::from_launcher_name("Launcher.exe"), Some(ReleasePlatform::Windows));
    assert_eq!(ReleasePlatform::from_launcher_name("Launcher"), Some(ReleasePlatform::Linux));
    assert_eq!(ReleasePlatform::from_launcher_name("Launcher-macos"), Some(ReleasePlatform::MacOS));
    // GitLab release-link labels (publish-release job).
    assert_eq!(ReleasePlatform::from_launcher_name("Windows"), Some(ReleasePlatform::Windows));
    assert_eq!(ReleasePlatform::from_launcher_name("Linux"), Some(ReleasePlatform::Linux));
    assert_eq!(ReleasePlatform::from_launcher_name("MacOS"), Some(ReleasePlatform::MacOS));
    // Lowercase index `platform` strings (CI jq / index publisher).
    assert_eq!(ReleasePlatform::from_launcher_name("windows"), Some(ReleasePlatform::Windows));
    assert_eq!(ReleasePlatform::from_launcher_name("linux"), Some(ReleasePlatform::Linux));
    assert_eq!(ReleasePlatform::from_launcher_name("macos"), Some(ReleasePlatform::MacOS));
    assert_eq!(ReleasePlatform::from_launcher_name("darwin"), Some(ReleasePlatform::MacOS));
    // Stray release assets must never be treated as a platform binary.
    assert_eq!(ReleasePlatform::from_launcher_name("SHA256SUMS.txt"), None);
    assert_eq!(ReleasePlatform::from_launcher_name("Launcher.dmg"), None);
    assert_eq!(ReleasePlatform::from_launcher_name("Launcher.zip"), None);
    assert_eq!(ReleasePlatform::from_launcher_name(""), None);
  }

  /// Per-architecture builds carry their architecture in the name; the bare
  /// Windows/Linux names are the x86_64 builds, the universal `Launcher-macos`
  /// stays arch-agnostic and unknown suffixes are rejected.
  #[test]
  fn launcher_asset_carries_its_architecture() {
    assert_eq!(
      parse_launcher_asset("Launcher-macos-arm64"),
      Some((ReleasePlatform::MacOS, Some(LauncherArch::Arm64)))
    );
    assert_eq!(
      parse_launcher_asset("Launcher-macos-x86_64"),
      Some((ReleasePlatform::MacOS, Some(LauncherArch::X86_64)))
    );
    assert_eq!(
      parse_launcher_asset("macos-aarch64"),
      Some((ReleasePlatform::MacOS, Some(LauncherArch::Arm64)))
    );
    // Linux and Windows arm64 builds; the bare names are x86_64.
    assert_eq!(
      parse_launcher_asset("Launcher-arm64"),
      Some((ReleasePlatform::Linux, Some(LauncherArch::Arm64)))
    );
    assert_eq!(
      parse_launcher_asset("Launcher-arm64.exe"),
      Some((ReleasePlatform::Windows, Some(LauncherArch::Arm64)))
    );
    assert_eq!(parse_launcher_asset("Launcher.exe"), Some((ReleasePlatform::Windows, Some(LauncherArch::X86_64))));
    assert_eq!(parse_launcher_asset("Launcher"), Some((ReleasePlatform::Linux, Some(LauncherArch::X86_64))));
    // The universal macOS binary and the platform labels stay arch-agnostic.
    assert_eq!(parse_launcher_asset("Launcher-macos"), Some((ReleasePlatform::MacOS, None)));
    assert_eq!(parse_launcher_asset("Windows"), Some((ReleasePlatform::Windows, None)));
    assert_eq!(parse_launcher_asset("Linux"), Some((ReleasePlatform::Linux, None)));
    assert_eq!(parse_launcher_asset("macos"), Some((ReleasePlatform::MacOS, None)));
    // Unknown suffixes and other formats are not launcher binaries.
    assert_eq!(parse_launcher_asset("Launcher-macos-riscv64"), None);
    assert_eq!(parse_launcher_asset("Launcher-arm64.dmg"), None);
    assert_eq!(parse_launcher_asset("Launcher-macos-arm64.dmg"), None);
    assert_eq!(parse_launcher_asset("Launcher-arm64.sha256"), None);
    assert_eq!(parse_launcher_asset("Launcher-macos-arm64"), Some((ReleasePlatform::MacOS, Some(LauncherArch::Arm64))));
  }
}
