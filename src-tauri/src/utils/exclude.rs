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

/// Sources, headers and build files of the addons SDK that ship with the game (a release archive and a patch alike):
/// the player builds the addons from the sources of the game, the releases used to carry the compiled libraries only.
/// They win over the exclude masks of a pack — `*.txt` of [`DEFAULT_EXCLUDE_PATTERNS`] would drop every
/// `CMakeLists.txt` of the SDK, `*.sh` the build scripts of `addons/ci/`. Build outputs of the SDK
/// (`addons/build`, `addons/.zig*`, the `bin/` of the samples) and the developer folders (`addons/dist`,
/// `addons/releases`, `addons/tests`) are not here and stay masked.
pub const SHIPPED_ADDON_SDK_PATTERNS: &[&str] = &[
  // The manual of the SDK and its superbuild
  "addons/README.md",
  "addons/CMakeLists.txt",
  "addons/CMakePresets.json",
  // Local build scripts and cross-compilation toolchains
  "addons/ci/**",
  "addons/cmake/**",
  // The Plugin API headers (gwp/gwp_api.h, gwp/gwp.hpp): a copy of the engine's, so the addons build without it
  "addons/sdk/**",
  // Shared code of the plugins (headers, compiled into every plugin)
  "addons/shared/**",
  // Every addon in the folder: its build file, its sources and the development guide; the manifests of the samples
  "addons/*/AGENTS.md",
  "addons/*/CMakeLists.txt",
  "addons/*/src/**",
  "addons/examples/*/*.ltx",
];

/// What never ships, even inside the SDK folders: build outputs a developer's tool leaves next to the sources
/// (symbols, objects, archives), the repository/editor state and the developer-only folders of the SDK
/// (`addons/build`, the zig toolchain of `addons/.zig`, the archives of `addons/dist` and `addons/releases`, the test
/// addons of `addons/tests`, the compiled libraries of the samples).
pub const NEVER_SHIPPED_PATTERNS: &[&str] = &[
  "*.pdb", "*.obj", "*.o", "*.a", "*.lib", "*.exp", "*.ilk", "*.log", "*.tmp", "*~",
  "*.git", "*.git/**", ".git*", "*/.git*", ".vs", ".vs/**", "*/.vs/**", ".vscode", ".vscode/**", "*/.vscode/**",
  "addons/build", "addons/build/**", "addons/.zig*", "addons/dist", "addons/dist/**",
  "addons/releases", "addons/releases/**", "addons/tests", "addons/tests/**",
  "addons/examples/*/bin", "addons/examples/*/bin/**",
];

/// Whether `rel` (relative to the packed folder) is a file of the addons SDK that always goes into the archive,
/// whatever the exclude masks say: see [`SHIPPED_ADDON_SDK_PATTERNS`] and [`NEVER_SHIPPED_PATTERNS`].
pub fn shipped_addon_sdk(rel: &std::path::Path) -> bool {
  static SETS: std::sync::LazyLock<(GlobSet, GlobSet)> = std::sync::LazyLock::new(|| {
    let build = |patterns: &[&str]| {
      let patterns: Vec<String> = patterns.iter().map(|p| p.to_string()).collect();
      build_set(&patterns).unwrap_or_else(|_| GlobSet::empty())
    };
    (build(SHIPPED_ADDON_SDK_PATTERNS), build(NEVER_SHIPPED_PATTERNS))
  });
  SETS.0.is_match(rel) && !SETS.1.is_match(rel)
}


#[cfg(test)]
mod tests {
  use super::*;
  use std::path::Path;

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

  /// The addons SDK ships with the game: its build files win over `*.txt`/`*.sh` of the defaults, while build
  /// outputs and the developer folders are not part of it.
  #[test]
  fn the_addon_sdk_ships_over_the_masks() {
    let masks = default_set();
    assert!(masks.is_match("addons/CMakeLists.txt"), "`*.txt` drops the builders by itself");
    for rel in [
      "addons/README.md",
      "addons/CMakeLists.txt",
      "addons/CMakePresets.json",
      "addons/ci/build-all.ps1",
      "addons/ci/package.sh",
      "addons/cmake/GwPlugin.cmake",
      "addons/cmake/toolchains/zig.cmake",
      "addons/sdk/include/gwp/gwp_api.h",
      "addons/sdk/include/gwp/gwp.hpp",
      "addons/sdk/README.md",
      "addons/shared/gw_shared/include/gw/shared/data_bus.hpp",
      "addons/gw_npc/AGENTS.md",
      "addons/gw_npc/CMakeLists.txt",
      "addons/examples/gw_sample_hello/AGENTS.md",
      "addons/gw_npc/src/gw_npc.cpp",
      "addons/gw_npc/src/state_mgr/state_mgr.h",
      "addons/examples/gw_sample_hello/CMakeLists.txt",
      "addons/examples/gw_sample_hello/addon.ltx",
      "addons/examples/gw_sample_hello/src/gw_sample_hello.cpp",
      "addons/examples/gw_sample_config/settings.ltx",
    ] {
      assert!(shipped_addon_sdk(Path::new(rel)), "{rel} belongs to the shipped addons SDK");
    }
    for rel in [
      "addons/build/x/src/a.cpp",
      "addons/.zig/zig.exe",
      "addons/dist/gw_addons_bin.zip",
      "addons/releases/plugins.zip",
      "addons/tests/test_entry/addon.ltx",
      "addons/examples/gw_sample_hello/bin/windows/x64/gw_sample_hello.dll",
      "addons/gw_npc/src/x.pdb",
      "addons/gw_npc/.gitignore",
      "gamedata/scripts/axr_main.script",
    ] {
      assert!(!shipped_addon_sdk(Path::new(rel)), "{rel} is not the shipped addons SDK");
    }
  }
}
