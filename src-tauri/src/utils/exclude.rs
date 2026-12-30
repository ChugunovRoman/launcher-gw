//! The exclude masks that every packing of the launcher applies: a release of the game, a patch and an addon package of
//! the workshop. The list is the same as `DEFAULT_EXCLUDE_PATTERNS` of the frontend (`src/consts.ts`, the Pack and
//! Releases views start from it); the backend adds it to the patterns the view sends, so a view that cuts the list
//! down (or an old frontend that sends nothing) still never packs a repo checkout, a cache or a dev artifact.

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};

/// Files and folders that never go into a package. Keep in sync with `DEFAULT_EXCLUDE_PATTERNS` of `src/consts.ts` (the
/// views) and of `catalog/validator/gwcat/package.py` (the catalog validator); `testvectors/package_paths.json`
/// (`excluded.masks`) pins the three lists.
pub const DEFAULT_EXCLUDE_PATTERNS: &[&str] = &[
  // Git files
  "*.git",
  "*.git/**",
  ".gitlab-ci.yml",
  "*/.gitlab-ci.yml",
  ".editorconfig",
  "*/.editorconfig",
  ".gitignore",
  "*/.gitignore",
  ".gitmodules",
  "*/.gitmodules",
  ".gitconfig",
  "*/.gitconfig",
  ".gitattributes",
  "*/.gitattributes",
  // Build/CI scripts
  "*.pl",
  "*.sh",
  // Game dev artifacts
  "utils/**",
  "utils",
  "*.rar",
  "*.zig",
  "addons/build",
  "addons/.zig*",
  ".vscode",
  ".vscode/**",
  "*/.vscode/**",
  // Game executables/config
  "xrLost.exe",
  "xrPlay.ini",
  "packer.exe",
  "gamedata/helpers",
  "gamedata/helpers/**",
  // Appdata caches/logs
  "appdata/*.ltx",
  "appdata/logs",
  "appdata/logs/**",
  "appdata/cache",
  "appdata/cache/**",
  "appdata/captures",
  "appdata/captures/**",
  "appdata/savedgames",
  "appdata/savedgames/**",
  "appdata/screenshots",
  "appdata/screenshots/**",
  "appdata/shaders_cache",
  "appdata/shaders_cache/**",
  "appdata/shaders_cache_oxr",
  "appdata/shaders_cache_oxr/**",
  "appdata/launcherdata",
  "appdata/launcherdata/**",
  "appdata/cdb_cache",
  "appdata/cdb_cache/**",
  "appdata/reports",
  "appdata/reports/**",
  "appdata/crashreports",
  "appdata/crashreports/**",
  "appdata/cached_dyn_textures",
  "appdata/cached_dyn_textures/**",
  // Custom configs
  "gamedata/configs/misc/armament/custom",
  "gamedata/configs/misc/armament/custom/**",
  // Faction editor settings (owned by the player via the in-game editor / the launcher's faction editor)
  "gamedata/configs/faction_editor_config.ltx",
  "gamedata/configs/faction_editor_config.write.ltx",
  "gamedata/configs/creatures/game_relations_custom.ltx",
  "gamedata/configs/misc/simulations/default_custom.ltx",
  "gamedata/configs/misc/simulation_objects_props_custom.ltx",
  "gamedata/configs/misc/squad_descr/custom",
  "gamedata/configs/misc/squad_descr/custom/**",
  // Debug symbols
  "*.pdb",
  "**/*.pdb",
  // Misc
  "*JSGME*",
  "*.lnk",
  "*.txt",
  "installer",
  "Compressor",
];

/// The defaults first, then the patterns of the caller (as the view sent them); empty lines and repeats are dropped.
pub fn with_defaults(patterns: &[String]) -> Vec<String> {
  let mut out: Vec<String> = DEFAULT_EXCLUDE_PATTERNS.iter().map(|p| p.to_string()).collect();
  for pattern in patterns {
    let pattern = pattern.trim();
    if !pattern.is_empty() && !out.iter().any(|p| p == pattern) {
      out.push(pattern.to_string());
    }
  }
  out
}

/// Game releases and patches have additional runtime state which is not
/// part of the shared addon package format.
pub fn game_patterns(patterns: &[String]) -> Vec<String> {
  let mut out = with_defaults(patterns);
  for mask in ["appdata/imgui.ini", "appdata/profiles", "appdata/profiles/**"] {
    if !out.iter().any(|entry| entry == mask) {
      out.push(mask.to_owned());
    }
  }
  out
}

/// A matcher of the masks over `/`-separated paths relative to the packed folder. Case-insensitive, as the packer of
/// the game (on Windows `Logs/` and `logs/` are one folder); `*` crosses `/` (globset default), so `*.git` also matches
/// the `.git` of a submodule deep inside the tree.
pub fn build_set(patterns: &[String]) -> Result<GlobSet, String> {
  let mut builder = GlobSetBuilder::new();
  for pattern in patterns {
    let glob = GlobBuilder::new(pattern)
      .case_insensitive(true)
      .build()
      .map_err(|e| format!("{}: {}", pattern, e))?;
    builder.add(glob);
  }
  builder.build().map_err(|e| e.to_string())
}

/// The matcher of [`DEFAULT_EXCLUDE_PATTERNS`] alone (the list is a constant, so building it cannot fail).
pub fn default_set() -> GlobSet {
  build_set(&with_defaults(&[])).unwrap_or_else(|_| GlobSet::empty())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_defaults_stay_whatever_the_view_sends() {
    let masks = with_defaults(&["*.tmp".to_string(), "*.git".to_string(), "  ".to_string()]);
    assert_eq!(masks.iter().filter(|p| *p == "*.git").count(), 1, "no repeats");
    assert!(masks.iter().any(|p| p == "*.tmp"), "the pattern of the view is kept");
    assert!(masks.iter().any(|p| p == "*.txt"), "the defaults are there");
  }

  #[test]
  fn git_never_ships_whatever_the_depth() {
    let set = default_set();
    assert!(set.is_match(".git"));
    assert!(set.is_match(".git/objects/ab/cdef"));
    assert!(set.is_match("gamedata/levels/aver/.git"));
    assert!(set.is_match("gamedata/levels/aver/.git/config"));
    assert!(set.is_match(".gitmodules"));
    assert!(set.is_match("appdata/logs/x.log"));
    assert!(set.is_match("bin/xrCore.pdb"));
    assert!(!set.is_match("gamedata/levels/aver/level.ltx"), "game data is packed");
    assert!(!set.is_match("gamedata/scripts/axr_main.script"));
  }
}
