fn main() {
  embed_addon_template();
  tauri_build::build();
}

/// The addon template of the workshop (plans/addon_workshop/impl.md §2) is built into the binary: every file of
/// `resources/addon_template` becomes `(relative posix path, include_bytes!)` in `$OUT_DIR/addon_template_files.rs`
/// (`service::workshop_template`). No crate for it: a plain walk of the folder.
fn embed_addon_template() {
  use std::path::{Path, PathBuf};

  fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
      if path.is_dir() {
        walk(&path, root, out);
      } else if path.is_file() {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        out.push((rel, path));
      }
    }
  }

  let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
  let root = manifest_dir.join("resources").join("addon_template");
  println!("cargo:rerun-if-changed=resources/addon_template");
  let mut files = Vec::new();
  walk(&root, &root, &mut files);
  let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
  for (rel, path) in files {
    // An absolute path (CARGO_MANIFEST_DIR is absolute); the raw string keeps the backslashes of Windows
    let abs = path.to_string_lossy().into_owned();
    code.push_str(&format!("  ({:?}, include_bytes!(r#\"{}\"#)),\n", rel, abs));
  }
  code.push_str("];\n");
  let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("addon_template_files.rs");
  std::fs::write(out, code).expect("write addon_template_files.rs");
}
