// Static release index reader.
//
// Per-provider: each provider has its own index with provider-specific URLs.
// The index is fetched with ETag-cached conditional GETs (304 does NOT count
// against the GitHub API rate limit).

use std::{collections::HashMap, time::Duration};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::consts::{
  GITHUB_INDEX_RAW_URL, GITHUB_PID, GITLAB_API_HOST, GITLAB_INDEX_PROJECT_ID, GITLAB_PID, INDEX_CACHE_TTL_SECS, INDEX_SCHEMA_VERSION,
};

// ---------------------------------------------------------------------------
// DTO — kept flat for serde; callers map to provider-specific types.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexAsset {
  pub name: String,
  pub size: u64,
  pub url: String,
  /// Expected SHA-256 copied from the release manifest by the index writer.
  /// None in old indexes → the launcher verifies size only.
  #[serde(default)]
  pub sha256: Option<String>,
  #[serde(default)]
  pub kind: crate::handlers::dto::ManifestFileKind,
  #[serde(default)]
  pub target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct IndexLauncherAsset {
  pub name: String,
  pub platform: String,
  pub size: u64,
  pub url: String,
  /// Expected SHA-256 of the launcher binary, copied from the release
  /// metadata by the index writer. None in old indexes → the launcher
  /// verifies the downloaded size only.
  #[serde(default)]
  pub sha256: Option<String>,
}

/// One engine artifact (per OS/distro/arch/edition) of a release.
/// See plans/launcher/engine-distribution-plan.md.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EngineAsset {
  pub name: String,
  pub size: u64,
  pub url: String,
  #[serde(default)]
  pub sha256: Option<String>,
  pub os: String,
  /// Linux only: build variant (`ubuntu`/`fedora`/`alpine`/`generic`).
  #[serde(default)]
  pub distro: Option<String>,
  pub arch: String,
  pub edition: String,
  /// True for `symbols-*.zip` (optional debug symbols).
  #[serde(default)]
  pub symbols: bool,
}

/// Engine downloads for a release, resolved from its `engine_1` repo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct EngineIndex {
  /// Engine version = the xray-16 release tag.
  pub version: String,
  #[serde(default)]
  pub assets: Vec<EngineAsset>,
  /// Addons API (Plugin API) version of this build, `MAJOR.MINOR.PATCH` of
  /// `GWP_API_VERSION_*` in `gwp_api.h` at the tag, read by the index
  /// publisher (plans/addons_api_support/11-catalog-distribution.md §6, K1/E1).
  /// None = unknown (an older index, a tag without the header).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub api_version: Option<String>,
}

/// Canonical file name of an engine artifact, rebuilt from its parsed fields:
/// `engine|symbols-<os>[-<distro>]-<arch>-<edition>.zip` with normalized
/// tokens. Synonym names (`x64`, `-Release.zip`) map to the same canonical
/// name — used to publish under one spelling and to deduplicate.
pub fn canonical_engine_asset_name(id: &crate::utils::engine::EngineAssetId) -> String {
  let kind = if id.symbols { "symbols" } else { "engine" };
  match id.distro.as_deref() {
    Some(distro) => format!("{}-{}-{}-{}-{}.zip", kind, id.os, distro, id.arch, id.edition),
    None => format!("{}-{}-{}-{}.zip", kind, id.os, id.arch, id.edition),
  }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LauncherIndex {
  pub version: String,
  pub assets: Vec<IndexLauncherAsset>,
  /// Legacy index hint. Background commits now revalidate independently via HTTP.
  #[serde(default)]
  pub bg_etag: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct IndexPatch {
  pub tag: String,
  #[serde(default)]
  pub base_patch: Option<String>,
  #[serde(default)]
  pub notes: Option<String>,
  #[serde(default)]
  pub manifest: Option<String>,
  #[serde(default)]
  pub assets: Vec<IndexAsset>,
  /// Faction-editor props this patch changes, mirrored from its
  /// `manifest.json`. Only used to flag a patch that is not installed yet;
  /// once installed, the marker and the fragment on disk are the source of
  /// truth. Empty for patches that change no settings.
  #[serde(default)]
  pub updated_fields: Vec<String>,
  /// True when the patch breaks existing save games, mirrored from its
  /// `manifest.json`. Drives the confirmation dialog before install; false
  /// in old indexes (the field post-dates schema 1).
  #[serde(default)]
  pub breaks_saves: bool,
  /// Engine downloads of the build this patch pins (plan §4.9), resolved
  /// from the release's `engine_1` repo. None = the patch does not move the
  /// engine (or an old index).
  #[serde(default)]
  pub engine: Option<EngineIndex>,
  /// Official addons shipped by this patch (K1/E6, 11 §8.6), from its manifest.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub first_party_addons: Vec<String>,
  /// SHA-256 of the official plugin libraries this patch ships (11 §8.6),
  /// from its manifest. None = not known (an older index or manifest).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_party_plugins: Option<Vec<crate::handlers::dto::FirstPartyPlugin>>,
  /// Publish date of the patch release (RFC3339) from the provider API
  /// (stage 9 A2). None = an index published before the field existed.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub published_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ReleaseIndexEntry {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub snapshot_tag: Option<String>,
  pub name: String,
  pub path: String,
  pub tag: String,
  #[serde(default)]
  pub exe_path: Option<String>,
  pub manifest: String,
  #[serde(default)]
  pub assets: Vec<IndexAsset>,
  #[serde(default)]
  pub patches: Vec<IndexPatch>,
  /// Engine downloads for this release (None = legacy, no engine downloads).
  #[serde(default)]
  pub engine: Option<EngineIndex>,
  // Size fields from the release manifest (populated by the writer from CDN).
  // 0 = unknown (e.g. manifest fetch failed during index publish).
  #[serde(default)]
  pub total_files_count: u32,
  #[serde(default)]
  pub total_size: u64,
  #[serde(default)]
  pub compressed_size: u64,
  /// Official addons shipped with the release (`addons/<id>/addon.ltx` of the
  /// packed game, K1/E6, 11 §8.6, §7.4): `trust = first_party` and the ids a
  /// third-party catalog may not use. Empty = an older index.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub first_party_addons: Vec<String>,
  /// SHA-256 of the official plugin libraries of the release (`plugin_sha256`
  /// of the `first_party` addons, 11 §8.6), from its manifest. None = not
  /// known (an older index or manifest).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_party_plugins: Option<Vec<crate::handlers::dto::FirstPartyPlugin>>,
  /// Publish date of the release (RFC3339) from the provider API (stage 9
  /// A2). None = an index published before the field existed.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub published_at: Option<String>,
}

impl ReleaseIndexEntry {
  pub fn rolling_tag(&self) -> Option<&str> {
    self.snapshot_tag.as_deref().filter(|s| super::pack_snapshot::dev_channel(&self.tag) && super::pack_snapshot::dev_build(s))
  }
}

#[test]
fn rolling_channel_and_provider_tags_are_distinct() {
  let mut entry: ReleaseIndexEntry = serde_json::from_value(serde_json::json!({
    "name": "Global War Dev", "path": "global-war-dev", "manifest": "manifest.json", "tag": "Global-War-Dev",
    "total_files_count": 1
  })).unwrap();
  assert!(entry.rolling_tag().is_none());
  let tag = super::pack_snapshot::new_dev_build();
  entry.snapshot_tag = Some(tag.clone());
  assert_eq!(entry.rolling_tag(), Some(tag.as_str()));
  assert_eq!(super::get_release::manifest_from_index_entry(&entry).unwrap().snapshot_tag, Some(tag));
  entry.tag = "0.6".into();
  assert!(entry.rolling_tag().is_none());
}


#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct IndexPreset {
  pub id: String,
  /// `key value` pairs for appdata/user.ltx (written as-is).
  #[serde(default)]
  pub options: HashMap<String, String>,
  /// `key = value` pairs for gamedata/configs/alife.ltx, section [alife] (written as-is).
  #[serde(default)]
  pub alife: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct IndexUserData {
  #[serde(default)]
  pub flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ReleaseIndex {
  pub schema: u32,
  pub generated_at: String,
  pub launcher: LauncherIndex,
  #[serde(default)]
  pub presets: Vec<IndexPreset>,
  #[serde(default)]
  pub users: HashMap<String, IndexUserData>,
  pub releases: Vec<ReleaseIndexEntry>,
}

// ---------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------

/// Resolve the raw URL for the static release index of the given provider.
pub(crate) fn index_raw_url(provider_id: &str) -> Result<String> {
  match provider_id {
    GITHUB_PID => Ok(GITHUB_INDEX_RAW_URL.to_string()),
    GITLAB_PID => {
      if GITLAB_INDEX_PROJECT_ID == 0 {
        bail!("GitLab release index is not configured (GITLAB_INDEX_PROJECT_ID = 0)");
      }
      Ok(format!(
        "{}/projects/{}/repository/files/index.json/raw?ref=master",
        GITLAB_API_HOST, GITLAB_INDEX_PROJECT_ID,
      ))
    }
    _ => bail!("Unknown provider '{}': no release index", provider_id),
  }
}

/// Fetch and parse the static release index for the given provider.
///
/// Uses ETag disk cache (`http_cache`) — a 304 does NOT count against the
/// API rate limit.  Returns `Err` if the index is not configured for this
/// provider, the network is down (and no stale cache exists), or the schema
/// version is incompatible (forces launcher self-update).
pub async fn load_index(provider_id: &str) -> Result<ReleaseIndex> {
  load_index_with_ttl(provider_id, Duration::from_secs(INDEX_CACHE_TTL_SECS)).await
}

/// Like `load_index` but with a caller-supplied TTL.  Pass `Duration::ZERO`
/// to force ETag revalidation (conditional GET) regardless of the normal
/// cache window — cheap for players (GitHub returns 304) and ensures the
/// launcher sees an index published from another machine within seconds.
pub async fn load_index_with_ttl(provider_id: &str, ttl: Duration) -> Result<ReleaseIndex> {
  let url = index_raw_url(provider_id)?;
  read_index(provider_id, &crate::utils::http_cache::SHARED_CLIENT, &url, ttl).await
}

pub(crate) async fn load_dev_index(api: &(dyn crate::providers::ApiProvider::ApiProvider + Send + Sync)) -> Result<ReleaseIndex> {
  let url = index_raw_url(api.id())?;
  read_index(api.id(), &crate::providers::dev_http(api, &url), &url, Duration::ZERO).await
}

async fn read_index(provider_id: &str, client: &reqwest::Client, url: &str, ttl: Duration) -> Result<ReleaseIndex> {
  let cached = crate::utils::http_cache::fetch(client, url, ttl).await?;

  let index: ReleaseIndex = serde_json::from_slice(&cached.bytes)?;

  // Only reject indices with a NEWER schema that we cannot parse.
  // Older schemas are read as-is — all new fields carry serde(default).
  if index.schema > INDEX_SCHEMA_VERSION {
    bail!(
      "Release index schema {} is not supported (expected {}). \
             Please update the launcher.",
      index.schema,
      INDEX_SCHEMA_VERSION,
    );
  }

  log::info!(
    "Release index loaded for provider '{}' (schema={}, {} releases, cache={:?})",
    provider_id,
    index.schema,
    index.releases.len(),
    cached.source,
  );

  Ok(index)
}

#[cfg(test)]
mod tests {
  use std::collections::HashMap;

  use super::*;

  #[test]
  fn release_index_users_round_trip() {
    let mut users = HashMap::new();
    users.insert(
      "6e0ead30-48de-4421-99db-cc8b381ad0b3".to_string(),
      IndexUserData {
        flags: vec!["allowPackMod".to_string()],
      },
    );

    let index = ReleaseIndex {
      schema: INDEX_SCHEMA_VERSION,
      generated_at: chrono::Utc::now().to_rfc3339(),
      launcher: LauncherIndex {
        version: "0.0.0".to_string(),
        assets: vec![],
        bg_etag: None,
      },
      presets: vec![],
      users,
      releases: vec![],
    };

    let json = serde_json::to_string(&index).unwrap();
    let parsed: ReleaseIndex = serde_json::from_str(&json).unwrap();

    assert_eq!(parsed.users.len(), 1);
    let user = parsed.users.get("6e0ead30-48de-4421-99db-cc8b381ad0b3").unwrap();
    assert_eq!(user.flags, vec!["allowPackMod".to_string()]);
  }

  #[test]
  fn launcher_asset_sha256_is_optional_and_round_trips() {
    // Old index (published before the hash was added): the asset must still
    // parse, with `sha256: None` so the updater falls back to the size check.
    let old = r#"{"name":"Launcher.exe","platform":"windows","size":123,"url":"https://x/Launcher.exe"}"#;
    let parsed: IndexLauncherAsset = serde_json::from_str(old).unwrap();
    assert_eq!(parsed.sha256, None);

    let new = r#"{"name":"Launcher.exe","platform":"windows","size":123,"url":"https://x/Launcher.exe","sha256":"ABCDEF"}"#;
    let parsed: IndexLauncherAsset = serde_json::from_str(new).unwrap();
    assert_eq!(parsed.sha256.as_deref(), Some("ABCDEF"));

    let json = serde_json::to_string(&parsed).unwrap();
    assert!(json.contains("\"sha256\":\"ABCDEF\""), "sha256 must be published: {}", json);
  }

  #[test]
  fn release_index_users_default_when_missing() {
    let json = r#"{"schema":1,"generated_at":"2026-09-11T00:00:00Z","launcher":{"version":"0.0.0","assets":[]},"releases":[]}"#;
    let parsed: ReleaseIndex = serde_json::from_str(json).unwrap();
    assert!(parsed.users.is_empty());
  }

  #[test]
  fn published_at_is_optional_and_round_trips() {
    // Stage 9 A2: entries and patches of an index published before the dates.
    let old = r#"{"name":"GW","path":"GW","tag":"v1","manifest":"https://x/manifest.json",
      "patches":[{"tag":"p1"}]}"#;
    let entry: ReleaseIndexEntry = serde_json::from_str(old).unwrap();
    assert_eq!(entry.published_at, None);
    assert_eq!(entry.patches[0].published_at, None);
    // Not written while unknown: older launchers see the same index.
    let json = serde_json::to_string(&entry).unwrap();
    assert!(!json.contains("published_at"), "{}", json);

    let mut entry = entry;
    entry.published_at = Some("2026-10-01T12:00:00Z".to_string());
    entry.patches[0].published_at = Some("2026-10-05T08:30:00Z".to_string());
    let json = serde_json::to_string(&entry).unwrap();
    let back: ReleaseIndexEntry = serde_json::from_str(&json).unwrap();
    assert_eq!(back.published_at.as_deref(), Some("2026-10-01T12:00:00Z"));
    assert_eq!(back.patches[0].published_at.as_deref(), Some("2026-10-05T08:30:00Z"));
  }
}
