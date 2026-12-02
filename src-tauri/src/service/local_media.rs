//! Media of the versions the player added himself (not from the catalog): cover, banner, screenshots, a tagline and a
//! description in one language. Kept only on this PC, never published:
//! `<launcher data>\local-media\<key>\media.json` plus the image files, `<key>` = a hash of the version name.
//! The view addresses an image as `local/<key>/<file>` (served by `get_index_image`); a new image of the editor comes
//! as `local/_new/<file>` and is stored under the key of the version on save.

use std::{
  collections::HashMap,
  path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::service::index_media::{MAX_IMAGE_BYTES, NewImage, VersionMedia, data_url, image_mime};

pub const LOCAL_PREFIX: &str = "local/";
/// The folder of the new images of the editor (they get the key of the version on save).
pub const NEW_KEY: &str = "_new";
const MEDIA_FILE: &str = "media.json";
const MAX_SCREENSHOTS: usize = 40;
const MAX_TAGLINE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 20_000;

/// `media.json` of one version: the images are file names inside its folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LocalMediaFile {
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cover: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub banner: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub screenshots: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub description: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tagline: Option<String>,
}

/// What the editor saves: images as `local/...` paths (kept ones or new ones sent alongside).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct LocalMediaInput {
  #[serde(default)]
  pub cover: Option<String>,
  #[serde(default)]
  pub banner: Option<String>,
  #[serde(default)]
  pub screenshots: Vec<String>,
  #[serde(default)]
  pub description: Option<String>,
  #[serde(default)]
  pub tagline: Option<String>,
}

/// The folder key of a version: the first 16 hex chars of the SHA-256 of its name (any name is a safe folder name).
pub fn key_of(name: &str) -> String {
  let digest = Sha256::digest(name.as_bytes());
  digest.iter().take(8).map(|b| format!("{:02x}", b)).collect()
}

fn file_ok(file: &str) -> bool {
  !file.is_empty()
    && file.len() <= 64
    && !file.starts_with('.')
    && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    && file.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && ["webp", "png", "jpg", "jpeg"].contains(&ext.to_ascii_lowercase().as_str()))
}

/// `local/<key>/<file>` -> (key, file); None for anything else (no traversal, no nested folders).
pub fn parse_path(path: &str) -> Option<(&str, &str)> {
  let rest = path.strip_prefix(LOCAL_PREFIX)?;
  let (key, file) = rest.split_once('/')?;
  let key_ok = key == NEW_KEY || (key.len() == 16 && key.chars().all(|c| c.is_ascii_hexdigit()));
  (key_ok && file_ok(file)).then_some((key, file))
}

fn view_path(key: &str, file: &str) -> String {
  format!("{}{}/{}", LOCAL_PREFIX, key, file)
}

fn clean_text(v: Option<String>, max: usize) -> Option<String> {
  let t = v?.trim().to_string();
  if t.is_empty() { None } else { Some(t.chars().take(max).collect()) }
}

fn to_view(key: &str, f: &LocalMediaFile) -> VersionMedia {
  VersionMedia {
    cover: f.cover.as_deref().map(|c| view_path(key, c)),
    banner: f.banner.as_deref().map(|b| view_path(key, b)),
    screenshots: f.screenshots.iter().map(|s| view_path(key, s)).collect(),
    description: f.description.clone(),
    tagline: f.tagline.clone(),
  }
}

fn read_file(dir: &Path) -> Option<LocalMediaFile> {
  let raw = std::fs::read(dir.join(MEDIA_FILE)).ok()?;
  match serde_json::from_slice::<LocalMediaFile>(&raw) {
    Ok(f) => Some(f),
    Err(e) => {
      log::warn!("local_media: {:?} is not valid: {}", dir, e);
      None
    }
  }
}

/// Media of every version that has some, by the version name.
pub fn load_all(root: &Path) -> HashMap<String, VersionMedia> {
  let mut out = HashMap::new();
  let Ok(entries) = std::fs::read_dir(root) else { return out };
  for e in entries.flatten() {
    let Some(key) = e.file_name().to_str().map(str::to_string) else { continue };
    if key == NEW_KEY || !e.file_type().is_ok_and(|t| t.is_dir()) {
      continue;
    }
    // A folder that does not belong to its name (copied by hand) is skipped, its images would not resolve.
    if let Some(f) = read_file(&e.path()).filter(|f| key_of(&f.name) == key) {
      out.insert(f.name.clone(), to_view(&key, &f));
    }
  }
  out
}

/// An image as a `data:` URL; None when it is not there or not an image.
pub fn load_image(root: &Path, path: &str) -> Option<String> {
  let (key, file) = parse_path(path)?;
  if key == NEW_KEY {
    return None;
  }
  let bytes = std::fs::read(root.join(key).join(file)).ok()?;
  if bytes.len() as u64 > MAX_IMAGE_BYTES {
    return None;
  }
  let mime = image_mime(&bytes)?;
  Some(data_url(mime, &bytes))
}

/// Saves the media of `name` and returns it as the view sees it. Every image the input names must be a kept image of
/// this version or one of `images`; files no longer named are removed; nothing left — the folder goes.
pub fn save(root: &Path, name: &str, input: LocalMediaInput, images: Vec<NewImage>) -> Result<Option<VersionMedia>> {
  // The name is kept as is (not trimmed): the view looks the media up by the exact version name.
  ensure!(!name.trim().is_empty() && name.chars().count() <= 200, "bad version name");
  ensure!(input.screenshots.len() <= MAX_SCREENSHOTS, "too many screenshots");
  let key = key_of(name);
  let dir = root.join(&key);

  // New images: decoded and checked before anything is written.
  let mut fresh: HashMap<String, Vec<u8>> = HashMap::new();
  for img in images {
    let Some((NEW_KEY, file)) = parse_path(&img.path) else { bail!("bad new image path '{}'", img.path) };
    let bytes = base64::engine::general_purpose::STANDARD.decode(img.data.as_bytes()).context("image is not base64")?;
    ensure!(bytes.len() as u64 <= MAX_IMAGE_BYTES, "image '{}' is too big", file);
    ensure!(image_mime(&bytes).is_some(), "'{}' is not a WebP, PNG or JPEG image", file);
    fresh.insert(file.to_string(), bytes);
  }

  // Each named image -> a file name in the folder of this version.
  let resolve = |path: &str| -> Result<String> {
    match parse_path(path) {
      Some((NEW_KEY, file)) if fresh.contains_key(file) => Ok(file.to_string()),
      Some((k, file)) if k == key && dir.join(file).is_file() => Ok(file.to_string()),
      _ => bail!("unknown image '{}'", path),
    }
  };
  let cover = input.cover.as_deref().map(resolve).transpose()?;
  let banner = input.banner.as_deref().map(resolve).transpose()?;
  let screenshots = input.screenshots.iter().map(|s| resolve(s)).collect::<Result<Vec<_>>>()?;
  let file = LocalMediaFile {
    name: name.to_string(),
    cover,
    banner,
    screenshots,
    description: clean_text(input.description, MAX_DESCRIPTION_CHARS),
    tagline: clean_text(input.tagline, MAX_TAGLINE_CHARS),
  };

  let empty = file.cover.is_none() && file.banner.is_none() && file.screenshots.is_empty() && file.description.is_none() && file.tagline.is_none();
  if empty {
    remove(root, name);
    return Ok(None);
  }

  std::fs::create_dir_all(&dir).with_context(|| format!("create {:?}", dir))?;
  for (f, bytes) in &fresh {
    std::fs::write(dir.join(f), bytes).with_context(|| format!("write {}", f))?;
  }
  let json = serde_json::to_vec_pretty(&file)?;
  let tmp = dir.join(format!("{}.tmp", MEDIA_FILE));
  std::fs::write(&tmp, json)?;
  std::fs::rename(&tmp, dir.join(MEDIA_FILE))?;

  // Images no longer named by the media go (replaced and removed ones, new ones picked but not kept).
  let used: std::collections::HashSet<&str> =
    file.cover.iter().chain(file.banner.iter()).chain(file.screenshots.iter()).map(String::as_str).collect();
  if let Ok(entries) = std::fs::read_dir(&dir) {
    for e in entries.flatten() {
      let n = e.file_name();
      let Some(n) = n.to_str() else { continue };
      if n != MEDIA_FILE && !used.contains(n) {
        let _ = std::fs::remove_file(e.path());
      }
    }
  }
  Ok(Some(to_view(&key, &file)))
}

/// Drops the media of `name` (the version was removed from the launcher).
pub fn remove(root: &Path, name: &str) {
  let dir: PathBuf = root.join(key_of(name));
  match std::fs::remove_dir_all(&dir) {
    Ok(()) => log::info!("local_media: removed the media of '{}'", name),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
    Err(e) => log::warn!("local_media: cannot remove {:?}: {}", dir, e),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

  fn tmp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gw_local_media_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
  }

  fn new_img(file: &str) -> NewImage {
    NewImage { path: format!("local/_new/{}", file), data: base64::engine::general_purpose::STANDARD.encode(PNG) }
  }

  #[test]
  fn paths_are_strict() {
    assert!(parse_path("local/_new/ab12cd34.webp").is_some());
    assert!(parse_path(&format!("local/{}/a.png", key_of("USF"))).is_some());
    for bad in ["local/../x.png", "local/_new/../x.png", "local/_new/x.exe", "local/zz/x.png", "media/a/x.png", "local/_new/.x.png"] {
      assert!(parse_path(bad).is_none(), "{}", bad);
    }
  }

  #[test]
  fn save_load_replace_and_clear() {
    let root = tmp_root("cycle");
    let key = key_of("USF");
    let input = LocalMediaInput {
      cover: Some("local/_new/c1.png".into()),
      screenshots: vec!["local/_new/s1.png".into(), "local/_new/s2.png".into()],
      description: Some("  Sidorovich fury  ".into()),
      ..Default::default()
    };
    let saved = save(&root, "USF", input, vec![new_img("c1.png"), new_img("s1.png"), new_img("s2.png"), new_img("unused.png")]).unwrap().unwrap();
    assert_eq!(saved.cover.as_deref(), Some(format!("local/{}/c1.png", key).as_str()));
    assert_eq!(saved.description.as_deref(), Some("Sidorovich fury"));
    assert!(!root.join(&key).join("unused.png").exists(), "a picked but unused image is not kept");
    assert!(load_image(&root, saved.screenshots[1].as_str()).unwrap().starts_with("data:image/png;base64,"));
    assert_eq!(load_all(&root)["USF"], saved);

    // Keep one screenshot, drop the cover: its file goes.
    let input = LocalMediaInput { screenshots: vec![saved.screenshots[1].clone()], ..Default::default() };
    let again = save(&root, "USF", input, vec![]).unwrap().unwrap();
    assert_eq!(again.cover, None);
    assert!(!root.join(&key).join("c1.png").exists());
    assert!(root.join(&key).join("s2.png").exists());

    // An image of another version or a missing new one is refused.
    let other = LocalMediaInput { cover: Some(format!("local/{}/c.png", key_of("Other"))), ..Default::default() };
    assert!(save(&root, "USF", other, vec![]).is_err());
    let missing = LocalMediaInput { cover: Some("local/_new/none.png".into()), ..Default::default() };
    assert!(save(&root, "USF", missing, vec![]).is_err());
    // Not an image.
    let fake = NewImage { path: "local/_new/f.png".into(), data: base64::engine::general_purpose::STANDARD.encode(b"text") };
    assert!(save(&root, "USF", LocalMediaInput { cover: Some("local/_new/f.png".into()), ..Default::default() }, vec![fake]).is_err());

    // Nothing left: the folder goes.
    assert_eq!(save(&root, "USF", LocalMediaInput::default(), vec![]).unwrap(), None);
    assert!(!root.join(&key).exists());
    assert!(load_all(&root).is_empty());
    let _ = std::fs::remove_dir_all(&root);
  }
}
