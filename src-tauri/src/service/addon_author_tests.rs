//! Tests of the author mode (stage K8, 11-catalog-distribution.md §3.4, §9): the check of a working folder, packing
//! and its split into parts (with a small limit instead of 2 GiB), the read-back by the rules of the validator and by
//! the installer of the launcher, and the GitHub release flow against a fake API (no network).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::AtomicBool;

use async_trait::async_trait;

use super::*;
use crate::service::addon_author_pack::{self as pack, Compression, PackInput, PackResult};
use crate::service::addon_author_publish::{self as publish, *};

// ---------------------------------------------------------------------------------------------------------------------
// Helpers

struct Tmp(PathBuf);

impl Drop for Tmp {
  fn drop(&mut self) {
    let _ = std::fs::remove_dir_all(&self.0);
  }
}

fn tmp(name: &str) -> Tmp {
  let dir = std::env::temp_dir().join(format!("gw_author_{}_{}", name, std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap();
  Tmp(dir)
}

fn write(path: &Path, bytes: &[u8]) {
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  std::fs::write(path, bytes).unwrap();
}

/// Bytes that do not compress (a simple LCG), so the parts are as large as the files.
fn noise(len: usize, seed: u32) -> Vec<u8> {
  let mut x = seed.wrapping_mul(2654435761).wrapping_add(1);
  (0..len)
    .map(|_| {
      x = x.wrapping_mul(1664525).wrapping_add(1013904223);
      (x >> 24) as u8
    })
    .collect()
}

const MANIFEST: &str = "[addon]\nid = my_pack\nversion = 1.2.0\ntype = content\napi_min = 0.1.0\n";

/// A working folder of `my_pack` 1.2.0: addon.ltx, some textures of noise, a script with a non-ASCII name, README.
fn addon_folder(root: &Path, textures: usize, size: usize) {
  write(&root.join("addon.ltx"), MANIFEST.as_bytes());
  for i in 0..textures {
    write(&root.join(format!("gamedata/textures/addons/my_pack/t_{:02}.dds", i)), &noise(size, i as u32));
  }
  write(&root.join("gamedata/scripts/my_pack_main.script"), b"function on_load(ctx) end\n");
  write(&root.join("gamedata/configs/text/rus/my_pack_тест.xml"), "<string_table/>".as_bytes());
  write(&root.join("README.md"), b"# my pack\n");
}

fn check(root: &Path) -> FolderCheck {
  check_folder(root, None, Some("my_pack"))
}

fn codes(f: &[Finding], level: Level) -> Vec<String> {
  f.iter().filter(|x| x.level == level).map(|x| x.code.clone()).collect()
}

fn do_pack(root: &Path, out: &Path, compression: Compression, part_max: u64) -> Result<PackResult, pack::PackError> {
  let c = check(root);
  assert_eq!(c.errors, 0, "{:?}", c.findings);
  let m = c.manifest.clone().unwrap();
  let input = PackInput { root, files: &c.files, manifest: &m, out_dir: out, compression, part_max };
  pack::pack(&input, &|_| {}, &AtomicBool::new(false))
}

/// The files of a folder: posix path -> bytes.
fn read_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
  walkdir::WalkDir::new(root)
    .into_iter()
    .flatten()
    .filter(|e| e.file_type().is_file())
    .map(|e| {
      let rel = e.path().strip_prefix(root).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
      (rel, std::fs::read(e.path()).unwrap())
    })
    .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The check

#[test]
fn ltx_like_the_validator() {
  let ini = Ltx::parse("\u{feff}[Addon] ; c\nid = x // c\nname = \"q\"\n[catalog]\n", false).unwrap();
  assert_eq!(ini.get("addon", "id"), Some("x"));
  assert_eq!(ini.get("ADDON", "name"), Some("q"));
  // catalog.ltx keeps https://, addon.ltx cuts it as the engine does
  let url = "[catalog]\nhomepage = https://example.com/x // note\n";
  assert_eq!(Ltx::parse(url, true).unwrap().get("catalog", "homepage"), Some("https://example.com/x"));
  assert_eq!(Ltx::parse(url, false).unwrap().get("catalog", "homepage"), Some("https:"));
  assert_eq!(Ltx::parse("[a\n", false).unwrap_err(), "section header without ']' (line 1)");
  assert!(Ltx::parse("[a]:b\n", false).unwrap_err().starts_with("unexpected text after section header"));
  assert!(Ltx::parse("[a]\n#include \"x\"\n", false).unwrap_err().starts_with("directives"));
  assert!(Ltx::parse("k = v\n", false).unwrap_err().starts_with("value outside of any section"));
  assert!(Ltx::parse("[a]\n = v\n", false).unwrap_err().starts_with("empty key"));
}

#[test]
fn manifest_rules() {
  let run = |text: &str| {
    let mut f = Findings::default();
    let m = check_manifest(text.as_bytes(), &mut f, Some("my_pack"));
    (m, f.0)
  };
  let (m, f) = run(MANIFEST);
  let m = m.unwrap();
  assert_eq!((m.id.as_str(), m.version.as_str(), m.type_name.as_str(), m.api_min.as_str()), ("my_pack", "1.2.0", "content", "0.1.0"));
  assert!(codes(&f, Level::Error).is_empty(), "{:?}", f);

  let (m, f) = run("[addon]\nid = my_pack\nversion = 01.2.0\ntype = weapons\n");
  assert_eq!(m.unwrap().version, "");
  let errors = codes(&f, Level::Error);
  assert!(errors.contains(&"manifest_bad_version".into()) && errors.contains(&"manifest_unknown_type".into()), "{:?}", f);
  // Decision 63 (as the validator): api_min is needed only by the code — no warning for a manifest of content
  assert!(!codes(&f, Level::Warning).contains(&"manifest_no_api_min".into()), "{:?}", f);
  for code in ["[lua]\nentry = my_pack_main\n", "[plugin]\nname = my_pack\n"] {
    let (m, f) = run(&format!("[addon]\nid = my_pack\nversion = 1.0.0\ntype = script\n{}", code));
    assert!(codes(&f, Level::Warning).contains(&"manifest_no_api_min".into()), "{} {:?}", code, f);
    assert!(!m.unwrap().code_sections.is_empty());
  }
  let (_, f) = run("[addon]\nid = my_pack\nversion = 1.0.0\ntype = script\napi_min = 0.0.0\n[lua]\nentry = my_pack_main\n");
  assert!(codes(&f, Level::Warning).contains(&"manifest_no_api_min".into()), "0.0.0 is not set: {:?}", f);
  let (_, f) = run("[addon]\nid = my_pack\nversion = 1.0.0\ntype = content\napi_min = 0.0.0\n");
  assert!(!codes(&f, Level::Warning).contains(&"manifest_no_api_min".into()), "{:?}", f);

  // [addon] game (plans/addon_game_compat/plan.md): the grammar and the warnings of the validator
  let game = |line: &str| run(&format!("[addon]\nid = my_pack\nversion = 1.0.0\ntype = content\n{}", line)).1;
  let f = game("");
  let warnings = codes(&f, Level::Warning);
  assert!(warnings.contains(&"manifest_no_game".into()) && !warnings.contains(&"manifest_empty_game".into()), "{:?}", f);
  let f = game("game =\n");
  let warnings = codes(&f, Level::Warning);
  assert!(warnings.contains(&"manifest_empty_game".into()) && warnings.contains(&"manifest_no_game".into()), "{:?}", f);
  let f = game("game = 0.5*-Beta, Global-War-Dev >= 0.5.5-patch3\n");
  assert!(f.iter().all(|x| !x.code.contains("game")), "{:?}", f);
  // `" "`: the quotes go, a blank stays — an empty item, as the validator says
  for bad in ["0.4-Alpha,, Global-War-Dev", "Global-War-Dev >=", "0.4 Alpha", "Global-War-Dev >= p*", "\" \""] {
    let f = game(&format!("game = {}\n", bad));
    assert_eq!(codes(&f, Level::Error), ["manifest_bad_game"], "{}: {:?}", bad, f);
  }

  // A manifest of content whose package has scripts: they need api_min too (api_min_needed_for_scripts)
  let layout = |manifest: &str, names: &[&str]| {
    let mut f = Findings::default();
    let m = check_manifest(manifest.as_bytes(), &mut f, None).unwrap();
    let files: BTreeMap<String, u64> = names.iter().map(|n| (n.to_string(), 1)).collect();
    let mut f = Findings::default();
    check_layout(&files, Some(&m), &mut f);
    codes(&f.0, Level::Warning).contains(&"manifest_no_api_min".to_string())
  };
  let content = "[addon]\nid = my_pack\nversion = 1.0.0\ntype = content\n";
  assert!(layout(content, &["addon.ltx", "gamedata/scripts/my_pack_x.script"]));
  assert!(layout(content, &["addon.ltx", "gamedata/scripts/lib/x.LUA"]));
  assert!(!layout(content, &["addon.ltx", "gamedata/textures/x.dds", "gamedata/configs/x.ltx"]));
  assert!(!layout("[addon]\nid = my_pack\nversion = 1.0.0\ntype = content\napi_min = 0.1.0\n", &["addon.ltx", "gamedata/scripts/x.script"]));
  // A bad api_min was an error already: no second finding
  assert!(!layout("[addon]\nid = my_pack\nversion = 1.0.0\ntype = content\napi_min = x\n", &["addon.ltx", "gamedata/scripts/x.script"]));

  let (_, f) = run("[addon]\nid = other\nversion = 1.0.0\ntype = ui\ndepends = a >= x\nload_after = Bad-Id\n[plugin]\nname = p\nrequired = true\n");
  let errors = codes(&f, Level::Error);
  for code in ["manifest_id_mismatch", "manifest_bad_depends", "manifest_bad_load_after", "manifest_plugin_required"] {
    assert!(errors.contains(&code.to_string()), "{} in {:?}", code, errors);
  }
  let (m, f) = run("[addon]\nid = My\n");
  assert!(m.is_none() && codes(&f, Level::Error) == ["manifest_bad_id"]);
  let (m, f) = run("[addon\nid = x\n");
  assert!(m.is_none() && codes(&f, Level::Error) == ["manifest_syntax"]);
}

#[test]
fn layout_rules() {
  let files: BTreeMap<String, u64> = [
    "addon.ltx",
    "README.md",
    "notes.txt",
    "my_pack.db",
    "bin/windows/x64/p.dll",
    "catalog/catalog.ltx",
    "textures/a.dds",
    "gamedata/textures/addons/other/a.dds",
    "gamedata/scripts/run.bat",
    "gamedata/textures/old.PNG",
    "gamedata/A.ltx",
    "gamedata/a.ltx",
  ]
  .iter()
  .map(|n| (n.to_string(), 1))
  .collect();
  let mut f = Findings::default();
  let m = check_manifest(MANIFEST.as_bytes(), &mut f, None).unwrap();
  check_layout(&files, Some(&m), &mut f);
  let errors = codes(&f.0, Level::Error);
  for code in [
    "package_unknown_file",
    "package_db_v1",
    "package_bin",
    "package_executable",
    "package_png",
    "package_catalog",
    "package_unknown_folder",
    "package_foreign_namespace",
    "package_case_collision",
  ] {
    assert!(errors.contains(&code.to_string()), "{} in {:?}", code, errors);
  }
  assert!(!f.0.iter().any(|x| x.path == "README.md"), "README is allowed at the root");

  let nested: BTreeMap<String, u64> = [("my_pack/addon.ltx".to_string(), 1)].into_iter().collect();
  let mut f = Findings::default();
  check_layout(&nested, None, &mut f);
  // As the validator: the nested folder is also an unknown folder at the root
  assert_eq!(codes(&f.0, Level::Error), ["package_nested", "package_unknown_folder"]);

  let mut f = Findings::default();
  for bad in ["a/../b", "/abs", "C:/x", "a/con.txt", "a/b.", "a/b?c", "a\\b"] {
    assert!(!check_name(bad, &mut f), "{}", bad);
  }
  assert!(check_name("gamedata/textures/тест.dds", &mut f));
}

#[test]
fn working_folder_leaves_the_repo_out() {
  let t = tmp("repo_out");
  addon_folder(&t.0, 1, 10);
  // The working folder is the checkout of the repo too: catalog/, .github/, .git/, .gitignore stay out of the package
  write(&t.0.join("catalog/catalog.ltx"), "[catalog]\nname = My pack\nsummary = {{summary}}\nmaintainers = ivan-petrov\nhomepage = https://example.com\n".as_bytes());
  write(&t.0.join("catalog/description.ru.md"), "Описание".as_bytes());
  write(&t.0.join(".github/workflows/release.yml"), b"x");
  write(&t.0.join(".git/HEAD"), b"x");
  write(&t.0.join(".gitignore"), b"x");
  // G2: the marker of the launcher (a folder it installed, a patch of the conflict editor) is no file of the package
  write(&t.0.join(".gw_addon.json"), br#"{"schema":1,"id":"my_pack","source":"local","version":"1.2.0"}"#);
  let c = check(&t.0);
  assert_eq!(c.excluded, [".git/", ".github/", ".gitignore", ".gw_addon.json", "catalog/"]);
  assert!(!c.findings.iter().any(|x| x.path == ".gw_addon.json"), "{:?}", c.findings);
  assert!(c.files.keys().all(|n| !n.starts_with("catalog/") && !n.starts_with(".")), "{:?}", c.files.keys());
  assert_eq!(c.tag, "v1.2.0");
  let card = c.card.unwrap();
  assert_eq!(card.name.get(""), Some(&"My pack".to_string()));
  assert_eq!(card.descriptions, ["description.ru.md"]);
  assert_eq!(card.license, "CC-BY-NC-4.0");
  assert_eq!(codes(&c.findings, Level::Error), ["repo_placeholder"]);
}

/// G2: a patch the conflict editor saved (with the launcher's marker) is checked and packed without removing the marker
/// by hand — the marker stays in the folder (the editor saves the patch again only with it), not in the package.
#[test]
fn a_patch_of_the_editor_is_packed() {
  use crate::service::merge_patch::{PatchSave, write_patch};
  let t = tmp("editor_patch");
  write(&t.0.join("a.script"), b"function f() end\n");
  let save = PatchSave {
    id: "patch_a_b".into(),
    targets: vec!["a".into(), "b".into()],
    name: "n".into(),
    file: "scripts\\x.script".into(),
    fragment: "function f() return 1 end".into(),
  };
  let dir = write_patch(&t.0.join("addons"), &save, &[("a".to_string(), t.0.join("a.script"))], "t1").unwrap();
  assert!(dir.join(".gw_addon.json").is_file());
  let c = check_folder(&dir, None, Some("patch_a_b"));
  assert_eq!(c.errors, 0, "{:?}", c.findings);
  assert_eq!(c.excluded, [".gw_addon.json"]);
  let m = c.manifest.clone().unwrap();
  let out = t.0.join("out");
  let input = PackInput { root: &dir, files: &c.files, manifest: &m, out_dir: &out, compression: Compression::Deflate, part_max: pack::default_part_max() };
  let packed = pack::pack(&input, &|_| {}, &AtomicBool::new(false)).unwrap();
  let mut names: Vec<String> = Vec::new();
  for a in &packed.assets {
    let zip = zip::ZipArchive::new(std::fs::File::open(&a.path).unwrap()).unwrap();
    names.extend(zip.file_names().map(|n| n.to_string()));
  }
  assert!(!names.iter().any(|n| n.ends_with(".gw_addon.json")), "{:?}", names);
  assert!(names.iter().any(|n| n == "addon.ltx") && names.iter().any(|n| n == "merge/targets.ltx"), "{:?}", names);
  // The editor still owns the folder: saved again without an error
  write_patch(&t.0.join("addons"), &save, &[], "t2").unwrap();
}

#[test]
fn catalog_images_and_limits() {
  let t = tmp("catalog");
  let dir = t.0.join("catalog");
  write(&dir.join("catalog.ltx"), b"[catalog]\nname_ru = x\nsummary = y\nhomepage = ftp://x\n");
  // icon of a wrong size, a screenshot of a wrong type, a jpeg too large on its side, a webp
  let png = |w: u32, h: u32| {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0]);
    b
  };
  write(&dir.join(LEGACY_ICON_NAME), &png(256, 256));
  write(&dir.join("screenshots/old.PNG"), &png(10, 10));
  write(&dir.join("docs/nested/old.png"), &png(20, 20));
  write(&dir.join("screenshots/renamed.webp"), &png(20, 20));
  write(&dir.join("screenshots/a.gif"), b"GIF89a");
  let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x04, 0x38, 0x0F, 0x00, 0x03];
  write(&dir.join("screenshots/b.jpg"), &jpeg);
  let mut webp = b"RIFF\x16\0\0\0WEBPVP8X\x0A\0\0\0\0\0\0\0".to_vec();
  webp.extend_from_slice(&[0x7F, 0x07, 0x00, 0x37, 0x04, 0x00]);
  write(&dir.join("screenshots/c.webp"), &webp);
  let mut icon = webp.clone();
  icon[24..30].copy_from_slice(&[0x7F, 0, 0, 0x7F, 0, 0]);
  write(&dir.join(ICON_NAME), &icon);
  assert_eq!(image_info(&png(256, 256)), Some(("png", 256, 256)));
  assert_eq!(image_info(&jpeg), Some(("jpeg", 3840, 1080)));
  assert_eq!(image_info(&webp), Some(("webp", 1920, 1080)));
  assert_eq!(validate_catalog_icon(&icon[..29]).unwrap_err().0, "catalog_icon_format");
  assert_eq!(validate_catalog_icon(&vec![0; ICON_MAX_BYTES as usize + 1]).unwrap_err().0, "catalog_icon_bytes");

  let mut f = Findings::default();
  let card = check_catalog(&dir, &mut f).unwrap();
  let errors = codes(&f.0, Level::Error);
  assert_eq!(f.0.iter().filter(|issue| issue.code == "catalog_png").count(), 2);
  for code in ["catalog_icon_legacy", "catalog_icon_size", "catalog_screenshot_type", "catalog_screenshot_size", "catalog_no_description", "catalog_bad_link"] {
    assert!(errors.contains(&code.to_string()), "{} in {:?}", code, errors);
  }
  assert_eq!(card.screenshots, 1);
  assert!(!card.icon);
}

// ---------------------------------------------------------------------------------------------------------------------
// Packing

#[test]
fn asset_names_and_split() {
  assert_eq!(pack::asset_name("my_pack", "1.2.0", 1, 1), "my_pack-1.2.0.zip");
  assert_eq!(pack::asset_name("my_pack", "1.2.0", 3, 4), "my_pack-1.2.0.part3.zip");
  let files: BTreeMap<String, u64> = [("addon.ltx", 100u64), ("b/Z.dds", 5000), ("b/a.dds", 5000), ("README.md", 10), ("c/x", 9000)].iter().map(|(n, s)| (n.to_string(), *s)).collect();
  assert_eq!(pack::package_order(&files), ["addon.ltx", "b/a.dds", "b/Z.dds", "c/x", "README.md"]);
  let max = 12_000;
  let groups = pack::split_parts(&files, max);
  assert_eq!(groups[0][0], "addon.ltx");
  let all: Vec<&String> = groups.iter().flatten().collect();
  assert_eq!(all.len(), files.len(), "every file once");
  for g in &groups {
    let estimate: u64 = g.iter().map(|n| pack::entry_estimate(n, files[n])).sum();
    assert!(g.len() == 1 || estimate <= max, "{:?} {}", g, estimate);
  }
  // A file over the limit gets a part of its own
  let big: BTreeMap<String, u64> = [("addon.ltx", 10u64), ("big", 50_000), ("small", 10)].iter().map(|(n, s)| (n.to_string(), *s)).collect();
  assert_eq!(pack::split_parts(&big, 12_000), vec![vec!["addon.ltx".to_string()], vec!["big".into()], vec!["small".into()]]);

  let mut f = Findings::default();
  let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
  assert_eq!(pack::classify_assets(&names(&["my_pack-1.2.0.part2.zip", "my_pack-1.2.0.part1.zip", "x.txt"]), "my_pack", "1.2.0", &mut f), ["my_pack-1.2.0.part1.zip", "my_pack-1.2.0.part2.zip"]);
  assert_eq!(codes(&f.0, Level::Warning), ["asset_unknown"]);
  let mut f = Findings::default();
  assert!(pack::classify_assets(&names(&["my_pack-1.2.0.zip", "my_pack-1.2.0.part1.zip"]), "my_pack", "1.2.0", &mut f).is_empty());
  assert_eq!(codes(&f.0, Level::Error), ["asset_whole_and_parts"]);
  let mut f = Findings::default();
  assert!(pack::classify_assets(&names(&["my_pack-1.2.0.part1.zip", "my_pack-1.2.0.part3.zip"]), "my_pack", "1.2.0", &mut f).is_empty());
  assert_eq!(codes(&f.0, Level::Error), ["asset_parts_gap"]);
  let mut f = Findings::default();
  assert!(pack::classify_assets(&names(&["my_pack-1.2.0.part01.zip"]), "my_pack", "1.2.0", &mut f).is_empty());
  assert_eq!(codes(&f.0, Level::Error), ["asset_no_package"]);
}

/// Stage K8, the check of 11 §12: a package larger than one asset is published in parts and installs. The limit is
/// 64 KiB instead of 2 GiB; the parts are read back by the rules of the validator and unpacked by the installer of the
/// launcher (`check_package`, `ServiceUnpacker`) into one folder equal to the working folder.
#[test]
fn package_over_the_limit_goes_in_parts_and_installs() {
  let t = tmp("parts");
  let src = t.0.join("src");
  addon_folder(&src, 6, 20_000);
  for compression in [Compression::Deflate, Compression::Zstd, Compression::Stored] {
    let out = t.0.join(format!("out_{:?}", compression));
    let part_max = 64 * 1024;
    let packed = do_pack(&src, &out, compression, part_max).unwrap();
    assert!(packed.assets.len() >= 2, "{:?}", packed.assets);
    for (i, a) in packed.assets.iter().enumerate() {
      assert_eq!(a.name, format!("my_pack-1.2.0.part{}.zip", i + 1));
      assert!(a.size <= part_max, "{} is {} bytes", a.name, a.size);
      assert_eq!(a.sha256.len(), 64);
    }
    assert_eq!(packed.tag, "v1.2.0");
    assert!(out.join(pack::PACK_FILE).is_file());

    let paths: Vec<PathBuf> = packed.assets.iter().map(|a| PathBuf::from(&a.path)).collect();
    let mut f = Findings::default();
    pack::check_assets(&paths, "my_pack", "1.2.0", part_max, &mut f);
    assert_eq!(f.errors(), 0, "{:?}", f.0);
    // addon.ltx is the first entry of part1
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&paths[0]).unwrap()).unwrap();
    assert_eq!(zip.by_index(0).unwrap().name(), "addon.ltx");

    crate::service::addon_install::check_package(&paths, packed.unpacked_size).unwrap();
    let installed = t.0.join(format!("installed_{:?}", compression));
    for p in &paths {
      let name = p.file_name().unwrap().to_string_lossy().into_owned();
      crate::service::unpack::ServiceUnpacker::new(|_: &str, _: &str, _: usize, _: usize| {}).extract_zip("my_pack", &name, p, &installed, false).unwrap();
    }
    assert_eq!(read_tree(&installed), read_tree(&src));
    let info = crate::service::addon_slots::read_manifest_info(&installed).unwrap();
    assert_eq!((info.id.as_str(), info.version.as_str()), ("my_pack", "1.2.0"));
  }
}

#[test]
fn small_package_is_one_zip_reproducible_and_reused() {
  let t = tmp("one");
  let src = t.0.join("src");
  addon_folder(&src, 2, 1000);
  let a = do_pack(&src, &t.0.join("a"), Compression::Deflate, pack::default_part_max()).unwrap();
  let b = do_pack(&src, &t.0.join("b"), Compression::Deflate, pack::default_part_max()).unwrap();
  assert_eq!(a.assets.len(), 1);
  assert_eq!(a.assets[0].name, "my_pack-1.2.0.zip");
  assert_eq!(a.assets[0].sha256, b.assets[0].sha256, "packing is reproducible");
  assert!(!a.reused);
  let again = do_pack(&src, &t.0.join("a"), Compression::Deflate, pack::default_part_max()).unwrap();
  assert!(again.reused);
  assert_eq!(again.assets, a.assets);
  // Another compression is another packing; the old archives of the version go
  let z = do_pack(&src, &t.0.join("a"), Compression::Zstd, pack::default_part_max()).unwrap();
  assert!(!z.reused && z.assets[0].sha256 != a.assets[0].sha256);
  let left: Vec<String> = std::fs::read_dir(t.0.join("a")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
  assert_eq!(left.len(), 2, "{:?}", left); // the zip and pack.json

  // A non-ASCII name has the UTF-8 flag of zip (bit 11) in the central directory, as the validator wants
  let bytes = std::fs::read(&a.assets[0].path).unwrap();
  let name = "gamedata/configs/text/rus/my_pack_тест.xml".as_bytes();
  let pos = bytes.windows(name.len()).rposition(|w| w == name).unwrap();
  let header = bytes[..pos].windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
  let flags = u16::from_le_bytes([bytes[header + 8], bytes[header + 9]]);
  assert_ne!(flags & 0x800, 0);
}

#[test]
fn a_same_version_manifest_edit_invalidates_a_restored_pack() {
  let t = tmp("manifest_changed");
  let src = t.0.join("src");
  let out = t.0.join("out");
  addon_folder(&src, 0, 0);
  let file = src.join("addon.ltx");
  let before = check(&src);
  let mtime = file.metadata().unwrap().modified().unwrap();
  let first = do_pack(&src, &out, Compression::Deflate, pack::default_part_max()).unwrap();
  write(&file, MANIFEST.replace("0.1.0", "0.2.0").as_bytes());
  std::fs::File::options().write(true).open(&file).unwrap().set_modified(mtime).unwrap();
  let after = check(&src);
  assert_eq!(before.tag, after.tag);
  assert_ne!(before.manifest_sha256, after.manifest_sha256);
  assert!(pack::current_manifest(&first).is_none());
  let second = do_pack(&src, &out, Compression::Deflate, pack::default_part_max()).unwrap();
  assert!(!second.reused);
  assert_ne!(first.assets[0].sha256, second.assets[0].sha256);
}

#[tokio::test]
async fn workshop_release_requires_the_packed_manifest_at_the_card_commit() {
  use crate::handlers::addon_author::{PublishRequest, verify_workshop_pack};
  use crate::service::workshop_git as git;

  let t = tmp("release_commit");
  let src = t.0.join("src");
  addon_folder(&src, 2, 45_000);
  let file = src.join("addon.ltx");
  write(&file, MANIFEST.replace('\n', "\r\n").as_bytes());
  let packed = do_pack(&src, &t.0.join("out"), Compression::Deflate, 64 * 1024).unwrap();
  assert!(packed.assets.len() > 1);
  let mut request: PublishRequest = serde_json::from_str(r#"{"repo":"o/my_pack"}"#).unwrap();
  verify_workshop_pack(&request, &packed).await.unwrap(); // Legacy author mode needs no repository.
  if git::version().is_none() {
    return;
  }
  git::init(&src).unwrap();
  for (key, value) in [("user.name", "Test"), ("user.email", "test@example.org"), ("core.autocrlf", "false")] {
    git::run_ok(Some(&src), &["config", key, value], None, std::time::Duration::from_secs(30)).unwrap();
  }
  let paths = ["addon.ltx".to_string()];
  write(&file, MANIFEST.as_bytes());
  git::commit_paths(&src, &paths, "v1").unwrap();
  let v1 = git::head(&src).unwrap();
  write(&file, MANIFEST.replace('\n', "\r\n").as_bytes());
  request.options.target_commitish = Some(v1.clone());
  request.pack_sha256 = Some(packed.assets.iter().map(|a| a.sha256.clone()).collect());
  verify_workshop_pack(&request, &packed).await.unwrap(); // CRLF in the zip, LF in git.
  write(&file, MANIFEST.replace("1.2.0", "2.0.0").as_bytes());
  git::commit_paths(&src, &paths, "v2").unwrap();
  request.options.target_commitish = git::head(&src);
  assert_eq!(verify_workshop_pack(&request, &packed).await.unwrap_err(), "AUTHOR_ERR_MANIFEST_CHANGED");
  write(&file, MANIFEST.replace('\n', "\r\n").as_bytes());
  // Restoring the working file still leaves the requested commit pointing at v2.
  assert_eq!(verify_workshop_pack(&request, &packed).await.unwrap_err(), "AUTHOR_ERR_MANIFEST_CHANGED");
  request.options.target_commitish = Some(v1);
  verify_workshop_pack(&request, &packed).await.unwrap();
  request.pack_sha256.as_mut().unwrap().pop();
  assert_eq!(verify_workshop_pack(&request, &packed).await.unwrap_err(), "AUTHOR_ERR_NOT_PACKED");
  crate::service::workshop::remove_dir_force(&src).unwrap();
}

#[test]
fn a_file_over_the_limit() {
  let t = tmp("big");
  let src = t.0.join("src");
  addon_folder(&src, 0, 0);
  write(&src.join("gamedata/textures/addons/my_pack/big.dds"), &vec![7u8; 200_000]);
  // Without compression it can never fit: refused before anything is written
  let err = do_pack(&src, &t.0.join("s"), Compression::Stored, 64 * 1024).unwrap_err();
  assert_eq!(err.code, pack::ERR_PART_TOO_LARGE);
  // Compressed it fits a part of its own
  let packed = do_pack(&src, &t.0.join("d"), Compression::Deflate, 64 * 1024).unwrap();
  assert!(packed.assets.iter().all(|a| a.size <= 64 * 1024));
  // Noise does not compress: the real size of the part is over the limit
  write(&src.join("gamedata/textures/addons/my_pack/big.dds"), &noise(200_000, 3));
  let err = do_pack(&src, &t.0.join("n"), Compression::Zstd, 64 * 1024).unwrap_err();
  assert_eq!(err.code, pack::ERR_PART_TOO_LARGE);
  assert!(!std::fs::read_dir(t.0.join("n")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")));
}

#[test]
fn output_inside_the_folder_is_refused() {
  let t = tmp("inside");
  addon_folder(&t.0, 1, 10);
  let err = do_pack(&t.0, &t.0.join("gamedata").join("dist").join("my_pack-1.2.0"), Compression::Deflate, pack::default_part_max()).unwrap_err();
  assert_eq!(err.code, pack::ERR_PACK);
  // The refused folder is not left behind (an empty `dist/my_pack-1.2.0` would be packed into the next run), the folders
  // that were there stay
  assert!(!t.0.join("gamedata").join("dist").exists());
  assert!(t.0.join("gamedata").join("textures").is_dir());
  // A file that cannot fit a part without compression: refused before packing, no empty folder either
  let t2 = tmp("refused_out");
  write(&t2.0.join("src/gamedata/textures/addons/my_pack/big.dds"), &vec![7u8; 200_000]);
  addon_folder(&t2.0.join("src"), 0, 0);
  std::fs::create_dir_all(t2.0.join("out")).unwrap();
  let err = do_pack(&t2.0.join("src"), &t2.0.join("out").join("my_pack-1.2.0"), Compression::Stored, 64 * 1024).unwrap_err();
  assert_eq!(err.code, pack::ERR_PART_TOO_LARGE);
  assert!(!t2.0.join("out").join("my_pack-1.2.0").exists());
  assert!(t2.0.join("out").is_dir());
  // The output named through `..` reaches a folder that was there (empty): a refusal never removes it, only the folders
  // the packing created itself (`new` on Linux, where `new/..` needs `new`)
  std::fs::create_dir_all(t2.0.join("old")).unwrap();
  let err = do_pack(&t2.0.join("src"), &t2.0.join("new").join("..").join("old"), Compression::Stored, 64 * 1024).unwrap_err();
  assert_eq!(err.code, pack::ERR_PART_TOO_LARGE);
  assert!(t2.0.join("old").is_dir(), "a folder that was there is kept");
  assert!(!t2.0.join("new").exists());
}

// ---------------------------------------------------------------------------------------------------------------------
// The release flow against a fake GitHub

#[derive(Default)]
struct FakeState {
  repo: Option<RepoInfo>,
  releases: Vec<RemoteRelease>,
  next_id: u64,
  /// Uploads of these names fail once, leaving a broken asset (`state = starter`) as GitHub may.
  fail_once: Vec<String>,
  /// Uploads of these names come back with another digest.
  corrupt: Vec<String>,
  calls: Vec<String>,
  /// The `body` of every update of a release (`None` — the notes are kept).
  bodies: Vec<Option<String>>,
}

struct FakeGitHub(StdMutex<FakeState>);

impl FakeGitHub {
  fn new() -> Self {
    let repo = RepoInfo { full_name: "Global-War-Addons/my_pack".into(), default_branch: "master".into(), private: false, can_push: true };
    FakeGitHub(StdMutex::new(FakeState { repo: Some(repo), next_id: 100, ..Default::default() }))
  }
  fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
    self.0.lock().unwrap()
  }
  fn calls(&self, prefix: &str) -> usize {
    self.state().calls.iter().filter(|c| c.starts_with(prefix)).count()
  }
  fn release(&self) -> RemoteRelease {
    self.state().releases[0].clone()
  }
}

#[async_trait]
impl ReleaseApi for FakeGitHub {
  async fn repo(&self, _owner: &str, _repo: &str) -> Result<RepoInfo, PublishError> {
    self.state().repo.clone().ok_or_else(|| perr(ERR_REPO_NOT_FOUND, "404"))
  }
  async fn find_release(&self, _o: &str, _r: &str, tag: &str) -> Result<Option<RemoteRelease>, PublishError> {
    Ok(self.state().releases.iter().find(|r| r.tag == tag).cloned())
  }
  async fn create_release(&self, _o: &str, _r: &str, new: &NewRelease) -> Result<RemoteRelease, PublishError> {
    let mut s = self.state();
    s.next_id += 1;
    s.calls.push(format!("create {} draft={}", new.tag, new.draft));
    let r = RemoteRelease { id: s.next_id, tag: new.tag.clone(), draft: new.draft, prerelease: new.prerelease, url: format!("https://github.com/x/releases/{}", s.next_id), assets: vec![] };
    s.releases.push(r.clone());
    Ok(r)
  }
  async fn update_release(&self, _o: &str, _r: &str, id: u64, patch: &ReleasePatch) -> Result<RemoteRelease, PublishError> {
    let mut s = self.state();
    s.calls.push(format!("update draft={} pre={}", patch.draft, patch.prerelease));
    s.bodies.push(patch.body.clone());
    let r = s.releases.iter_mut().find(|r| r.id == id).unwrap();
    r.draft = patch.draft;
    r.prerelease = patch.prerelease;
    Ok(r.clone())
  }
  async fn delete_asset(&self, _o: &str, _r: &str, asset_id: u64) -> Result<(), PublishError> {
    let mut s = self.state();
    s.calls.push(format!("delete {}", asset_id));
    for r in s.releases.iter_mut() {
      r.assets.retain(|a| a.id != asset_id);
    }
    Ok(())
  }
  async fn upload_asset(
    &self,
    _o: &str,
    _r: &str,
    release_id: u64,
    name: &str,
    path: &Path,
    size: u64,
    progress: UploadProgress<'_>,
    _cancel: &AtomicBool,
  ) -> Result<RemoteAsset, PublishError> {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.len() as u64, size);
    let mut s = self.state();
    s.calls.push(format!("upload {}", name));
    s.next_id += 1;
    let id = s.next_id;
    let release = s.releases.iter_mut().find(|r| r.id == release_id).unwrap();
    assert!(!release.assets.iter().any(|a| a.name == name), "GitHub refuses a second asset of one name");
    if let Some(i) = s.fail_once.iter().position(|n| n == name) {
      s.fail_once.remove(i);
      let release = s.releases.iter_mut().find(|r| r.id == release_id).unwrap();
      release.assets.push(RemoteAsset { id, name: name.into(), size: size / 2, state: "starter".into(), sha256: None });
      return Err(perr(ERR_NETWORK, "connection reset"));
    }
    let mut sha = crate::utils::hash::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    if s.corrupt.iter().any(|n| n == name) {
      sha = "0".repeat(64);
    }
    let asset = RemoteAsset { id, name: name.into(), size, state: "uploaded".into(), sha256: Some(sha) };
    s.releases.iter_mut().find(|r| r.id == release_id).unwrap().assets.push(asset.clone());
    progress(size, size);
    Ok(asset)
  }
}

fn packed_parts(t: &Tmp) -> PackResult {
  let src = t.0.join("src");
  addon_folder(&src, 6, 20_000);
  do_pack(&src, &t.0.join("out"), Compression::Deflate, 64 * 1024).unwrap()
}

async fn run(api: &FakeGitHub, p: &PackResult, options: &PublishOptions) -> Result<PublishReport, PublishError> {
  let input = PublishInput { owner: "Global-War-Addons", repo: "my_pack", id: &p.id, version: &p.version, assets: &p.assets, options };
  publish::publish(api, &input, &|_| {}, &AtomicBool::new(false)).await
}

async fn plan_of(api: &FakeGitHub, p: &PackResult, options: &PublishOptions) -> PublishPlan {
  let input = PublishInput { owner: "Global-War-Addons", repo: "my_pack", id: &p.id, version: &p.version, assets: &p.assets, options };
  publish::make_plan(api, &input).await.unwrap()
}

#[tokio::test]
async fn publish_creates_a_draft_uploads_parts_then_publishes() {
  let t = tmp("pub_new");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  let opts = PublishOptions { notes: "changes".into(), ..Default::default() };
  let plan = plan_of(&api, &p, &opts).await;
  assert_eq!(plan.release, ReleaseAction::Create);
  assert!(plan.will_publish && plan.blocked.is_empty());
  assert!(plan.steps.iter().all(|s| s.action == AssetAction::Upload));
  assert_eq!(plan.upload_bytes, p.assets.iter().map(|a| a.size).sum::<u64>());

  let report = run(&api, &p, &opts).await.unwrap();
  assert!(report.created && report.published && !report.draft);
  assert_eq!(report.uploaded, p.assets.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
  let calls = api.state().calls.clone();
  assert_eq!(calls.first().unwrap(), "create v1.2.0 draft=true");
  assert_eq!(calls.last().unwrap(), "update draft=false pre=false");
  assert_eq!(calls[1], "upload my_pack-1.2.0.part1.zip", "part1 (addon.ltx) first");
  assert!(!api.release().draft);

  // The same run again: nothing to do, nothing changed
  let plan = plan_of(&api, &p, &opts).await;
  assert!(plan.up_to_date && plan.blocked.is_empty() && plan.release == ReleaseAction::Published);
  let before = api.state().calls.len();
  let report = run(&api, &p, &opts).await.unwrap();
  assert_eq!(report.skipped.len(), p.assets.len());
  assert!(report.uploaded.is_empty() && !report.published);
  assert_eq!(api.state().calls.len(), before);
}

#[tokio::test]
async fn an_interrupted_upload_continues_in_the_draft() {
  let t = tmp("pub_resume");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  api.state().fail_once.push(p.assets[1].name.clone());
  let err = run(&api, &p, &PublishOptions::default()).await.unwrap_err();
  assert_eq!(err.code, ERR_NETWORK);
  let r = api.release();
  assert!(r.draft, "never published half a package");
  assert_eq!(r.assets.len(), 2);

  let plan = plan_of(&api, &p, &PublishOptions::default()).await;
  assert_eq!(plan.release, ReleaseAction::Draft);
  assert_eq!(plan.steps[0].action, AssetAction::Skip);
  assert_eq!((plan.steps[1].action, plan.steps[1].reason.as_str()), (AssetAction::Replace, "broken"));
  let report = run(&api, &p, &PublishOptions::default()).await.unwrap();
  assert_eq!(report.skipped, [p.assets[0].name.clone()]);
  assert_eq!(report.replaced, [p.assets[1].name.clone()]);
  assert!(report.published && !report.created);
  assert_eq!(api.calls("create"), 1);
  let r = api.release();
  assert_eq!(r.assets.len(), p.assets.len());
  assert!(r.assets.iter().all(|a| a.state == "uploaded"));
}

#[tokio::test]
async fn a_published_release_is_not_changed_silently() {
  let t = tmp("pub_changed");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  run(&api, &p, &PublishOptions::default()).await.unwrap();
  // The author changed a file and packed the same version again
  let src = t.0.join("src");
  write(&src.join("gamedata/scripts/my_pack_main.script"), b"function on_load(ctx) print(1) end\n");
  let p2 = do_pack(&src, &t.0.join("out"), Compression::Deflate, 64 * 1024).unwrap();
  assert_ne!(p2.assets[0].sha256, p.assets[0].sha256);

  let plan = plan_of(&api, &p2, &PublishOptions::default()).await;
  assert_eq!(plan.blocked, ERR_PUBLISHED_CHANGE);
  assert_eq!(plan.steps[0].action, AssetAction::Conflict);
  // G14: the plan names the beta flag of the published release (the run keeps it; the view warns when it differs)
  assert_eq!(plan.release_prerelease, Some(false));
  assert_eq!(plan_of(&api, &p2, &PublishOptions { prerelease: true, ..Default::default() }).await.release_prerelease, Some(false));
  let before = api.state().calls.len();
  let err = run(&api, &p2, &PublishOptions::default()).await.unwrap_err();
  assert_eq!(err.code, ERR_PUBLISHED_CHANGE);
  assert_eq!(api.state().calls.len(), before, "nothing touched");
  assert_eq!(api.release().assets[0].sha256.as_deref(), Some(p.assets[0].sha256.as_str()));

  // Explicitly allowed: the changed part is replaced
  let allow = PublishOptions { allow_change_published: true, ..Default::default() };
  let report = run(&api, &p2, &allow).await.unwrap();
  assert_eq!(report.replaced, [p2.assets[0].name.clone()]);
  assert!(!report.published, "it was published already");
}

#[tokio::test]
async fn a_published_release_missing_assets_is_blocked() {
  let t = tmp("pub_missing");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  // Published by hand with part1 only
  api.create_release("o", "my_pack", &NewRelease { tag: "v1.2.0".into(), name: "1.2.0".into(), body: String::new(), draft: false, prerelease: false, target_commitish: None }).await.unwrap();
  {
    let first = &p.assets[0];
    let asset = RemoteAsset { id: 1, name: first.name.clone(), size: first.size, state: "uploaded".into(), sha256: Some(first.sha256.clone()) };
    api.state().releases[0].assets.push(asset);
  }
  let plan = plan_of(&api, &p, &PublishOptions::default()).await;
  assert_eq!(plan.blocked, ERR_PUBLISHED_CHANGE);
  assert_eq!(plan.steps[1].action, AssetAction::Upload);
  assert_eq!(run(&api, &p, &PublishOptions::default()).await.unwrap_err().code, ERR_PUBLISHED_CHANGE);
}

#[tokio::test]
async fn a_draft_loses_the_assets_of_another_split() {
  let t = tmp("pub_stale");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  let keep = PublishOptions { keep_draft: true, ..Default::default() };
  // An earlier attempt of the version as one zip, plus a foreign file
  api.create_release("o", "my_pack", &NewRelease { tag: "v1.2.0".into(), name: "1.2.0".into(), body: String::new(), draft: true, prerelease: false, target_commitish: None }).await.unwrap();
  {
    let mut s = api.state();
    s.releases[0].assets.push(RemoteAsset { id: 7, name: "my_pack-1.2.0.zip".into(), size: 5, state: "uploaded".into(), sha256: None });
    s.releases[0].assets.push(RemoteAsset { id: 8, name: "notes.txt".into(), size: 5, state: "uploaded".into(), sha256: None });
  }
  let plan = plan_of(&api, &p, &keep).await;
  assert!(!plan.will_publish);
  assert_eq!(plan.other_assets, ["notes.txt"]);
  assert!(plan.steps.iter().any(|s| s.name == "my_pack-1.2.0.zip" && s.action == AssetAction::Delete));
  let report = run(&api, &p, &keep).await.unwrap();
  assert_eq!(report.deleted, ["my_pack-1.2.0.zip"]);
  assert!(report.draft && !report.published);
  let names: Vec<String> = api.release().assets.iter().map(|a| a.name.clone()).collect();
  let mut f = Findings::default();
  assert_eq!(pack::classify_assets(&names, "my_pack", "1.2.0", &mut f).len(), p.assets.len());
  assert_eq!(f.errors(), 0);
}

#[tokio::test]
async fn a_corrupted_upload_is_removed() {
  let t = tmp("pub_corrupt");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  api.state().corrupt.push(p.assets[0].name.clone());
  let err = run(&api, &p, &PublishOptions::default()).await.unwrap_err();
  assert_eq!(err.code, ERR_UPLOAD_MISMATCH);
  let r = api.release();
  assert!(r.draft && r.assets.is_empty());
}

#[tokio::test]
async fn the_repo_and_the_token() {
  let api = FakeGitHub::new();
  assert_eq!(check_repo(&api, "o", "other", "my_pack").await.unwrap_err().code, ERR_REPO_NAME);
  assert!(check_repo(&api, "Global-War-Addons", "my_pack", "my_pack").await.is_ok());
  api.state().repo.as_mut().unwrap().full_name = "Global-War-Addons/My_Pack".into();
  assert_eq!(check_repo(&api, "Global-War-Addons", "my_pack", "my_pack").await.unwrap_err().code, ERR_REPO_NAME);
  api.state().repo = Some(RepoInfo { full_name: "o/my_pack".into(), default_branch: "master".into(), private: false, can_push: false });
  assert_eq!(check_repo(&api, "o", "my_pack", "my_pack").await.unwrap_err().code, ERR_NO_PUSH);
  api.state().repo = None;
  assert_eq!(check_repo(&api, "o", "my_pack", "my_pack").await.unwrap_err().code, ERR_REPO_NOT_FOUND);

  // G14: a 403 of GitHub is told apart — the rate limit, a rule of the organization for tokens, a missing role
  assert_eq!(status_code(401, "Bad credentials"), ERR_AUTH);
  assert_eq!(status_code(403, r#"{"message":"API rate limit exceeded for user ID 1."}"#), ERR_GITHUB);
  assert_eq!(status_code(403, r#"{"message":"You have exceeded a secondary rate limit."}"#), ERR_GITHUB);
  assert_eq!(
    status_code(403, r#"{"message":"The 'Global-War-Addons' organization forbids access via a fine-grained personal access tokens if the token's lifetime is greater than 366 days."}"#),
    ERR_TOKEN_POLICY
  );
  assert_eq!(status_code(403, r#"{"message":"Resource protected by organization SAML enforcement."}"#), ERR_TOKEN_POLICY);
  assert_eq!(status_code(403, r#"{"message":"Resource not accessible by personal access token"}"#), ERR_NO_PUSH);
  assert_eq!(status_code(404, r#"{"message":"Not Found"}"#), ERR_REPO_NOT_FOUND);
  assert_eq!(status_code(422, "Validation Failed"), ERR_GITHUB);

  let pr = |s: &str| parse_repo(s).map(|(o, r)| format!("{}/{}", o, r));
  assert_eq!(pr("Global-War-Addons/my_pack").as_deref(), Some("Global-War-Addons/my_pack"));
  assert_eq!(pr(" https://github.com/Global-War-Addons/my_pack.git ").as_deref(), Some("Global-War-Addons/my_pack"));
  assert_eq!(pr("https://github.com/o/my_pack/releases").as_deref(), Some("o/my_pack"));
  assert_eq!(pr("my_pack"), None);
  assert_eq!(pr("a/b/c"), None);
  assert_eq!(pr("o/../x"), None);
}

#[tokio::test]
async fn a_changed_local_asset_is_not_uploaded() {
  let t = tmp("pub_local");
  let p = packed_parts(&t);
  std::fs::write(&p.assets[0].path, b"x").unwrap();
  let api = FakeGitHub::new();
  assert_eq!(run(&api, &p, &PublishOptions::default()).await.unwrap_err().code, ERR_LOCAL_CHANGED);
  assert_eq!(api.state().calls.len(), 0);
}


// ---------------------------------------------------------------------------------------------------------------------
// Review fixes

#[test]
fn reserved_ids_and_the_slots_folder() {
  let mut f = Findings::default();
  check_manifest(b"[addon]
id = sdk
version = 1.0.0
type = content
", &mut f, None).unwrap();
  assert!(codes(&f.0, Level::Error).contains(&"manifest_reserved_id".to_string()), "{:?}", f.0);
  // gw_* and the names of reserved_ids.ltx: the community CI refuses them, the official addons take them
  let mut f = Findings::default();
  check_manifest(b"[addon]
id = gw_test
version = 1.0.0
type = content
", &mut f, None).unwrap();
  assert!(codes(&f.0, Level::Warning).contains(&"manifest_reserved_id".to_string()), "{:?}", f.0);
  assert_eq!(f.errors(), 0, "{:?}", f.0);

  // slots/ is allowed without [slot.*] sections, as package.py `allowed_dirs`
  let t = tmp("slots");
  addon_folder(&t.0, 1, 10);
  write(&t.0.join("slots/my_pack.ui.hud/gamedata/configs/x.ltx"), b"[x]
");
  let c = check(&t.0);
  assert!(!codes(&c.findings, Level::Error).contains(&"package_unknown_folder".to_string()), "{:?}", c.findings);
}

/// A packing that fails on a later part removes the parts written before it: no `<id>-<ver>.part1.zip` is left that
/// an author could take for the whole package.
#[test]
fn a_failed_packing_leaves_no_parts() {
  let t = tmp("fail_parts");
  let src = t.0.join("src");
  addon_folder(&src, 2, 20_000);
  write(&src.join("gamedata/textures/addons/my_pack/z_big.dds"), &noise(200_000, 9));
  let out = t.0.join("out");
  let err = do_pack(&src, &out, Compression::Zstd, 64 * 1024).unwrap_err();
  assert_eq!(err.code, pack::ERR_PART_TOO_LARGE);
  let left: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
  assert!(left.is_empty(), "{:?}", left);

  // Cancelled: the same
  let c = check(&src);
  let m = c.manifest.clone().unwrap();
  std::fs::remove_file(src.join("gamedata/textures/addons/my_pack/z_big.dds")).unwrap();
  let c = check(&src);
  let input = PackInput { root: &src, files: &c.files, manifest: &m, out_dir: &out, compression: Compression::Deflate, part_max: 64 * 1024 };
  let cancel = AtomicBool::new(false);
  let progress = |p: pack::PackProgress| {
    if p.stage == "hash" {
      cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
  };
  let err = pack::pack(&input, &progress, &cancel).unwrap_err();
  assert_eq!(err.code, pack::ERR_CANCELLED);
  let left: Vec<String> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
  assert!(left.is_empty(), "{:?}", left);
}

/// Empty notes of a run keep the notes the author wrote in the draft on GitHub; written notes replace them.
#[tokio::test]
async fn empty_notes_keep_the_notes_of_the_release() {
  let t = tmp("pub_notes");
  let p = packed_parts(&t);
  let api = FakeGitHub::new();
  let keep = PublishOptions { keep_draft: true, ..Default::default() };
  run(&api, &p, &keep).await.unwrap();
  run(&api, &p, &keep).await.unwrap(); // a kept draft found again: updated
  run(&api, &p, &PublishOptions::default()).await.unwrap(); // published
  assert_eq!(api.state().bodies, [None, None]);
  let api = FakeGitHub::new();
  run(&api, &p, &PublishOptions { notes: "fixes".into(), ..Default::default() }).await.unwrap();
  assert_eq!(api.state().bodies, [Some("fixes".to_string())]);
}
