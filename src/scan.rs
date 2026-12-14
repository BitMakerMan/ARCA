use crate::archive::{Lock, Manifest};
use anyhow::{anyhow, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Read-only inventory of a local folder. It does not copy, move or
/// create locks: it only shows what is there before proposing an import.
pub fn scan(path: &Path, max_depth: usize, max_entries: usize) -> Result<Value> {
    let root = std::fs::canonicalize(path)
        .with_context(|| format!("folder not accessible: {}", path.display()))?;
    if !root.is_dir() {
        return Err(anyhow!("not a folder: {}", root.display()));
    }

    let mut stack = vec![(root.clone(), 0usize)];
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut seen = 0usize;
    let mut truncated = false;
    let mut dirs: BTreeMap<PathBuf, DirStat> = BTreeMap::new();

    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth {
            // Too deep: skip this branch, but keep scanning its siblings.
            continue;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > max_entries {
                truncated = true;
                break;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if meta.is_dir() {
                if name == ".git" {
                    if let Some(parent) = path.parent() {
                        dirs.entry(parent.to_path_buf()).or_default().has_git = true;
                    }
                    continue;
                }
                stack.push((path, depth + 1));
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            total_bytes += meta.len();
            total_files += 1;
            let weights = is_model_weight(&name);
            let dataset = is_dataset_file(&name);
            if !weights && !dataset && !is_model_aux(&name) {
                continue;
            }
            let candidate_dir = path.parent().unwrap_or(&root).to_path_buf();
            let stat = dirs.entry(candidate_dir).or_default();
            stat.bytes += meta.len();
            stat.files += 1;
            if weights {
                stat.has_weights = true;
            }
            if dataset {
                stat.has_dataset = true;
            }
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                *stat.formats.entry(ext.to_ascii_lowercase()).or_insert(0) += 1;
            }
            if name.starts_with("readme") {
                stat.has_readme = true;
            }
            if name == "config.json" {
                stat.has_config = true;
            }
        }
        if truncated {
            break;
        }
    }

    dirs.retain(|_, stat| stat.has_weights || stat.has_dataset || stat.has_git);
    let mut candidates: Vec<Value> = dirs
        .into_iter()
        .map(|(dir, stat)| {
            let relative = dir
                .strip_prefix(&root)
                .map(|p| p.display().to_string().replace('\\', "/"))
                .unwrap_or_default();
            json!({
                "path": display_path(&dir),
                "relative": relative,
                "bytes": stat.bytes,
                "files": stat.files,
                "formats": stat.formats,
                "has_readme": stat.has_readme,
                "has_config": stat.has_config,
                "has_weights": stat.has_weights,
                "has_dataset": stat.has_dataset,
                "has_git": stat.has_git,
            })
        })
        .collect();
    candidates.sort_by_key(|value| {
        std::cmp::Reverse(value.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0))
    });
    let candidates_total = candidates.len();
    candidates.truncate(120);
    let candidates_truncated = candidates.len() < candidates_total;
    add_proposals(&root, &mut candidates);

    let (archive, archive_items) = describe_archive(&root);

    Ok(json!({
        "root": display_path(&root),
        "read_only": true,
        "max_depth": max_depth,
        "total_bytes": total_bytes,
        "total_files": total_files,
        "truncated": truncated,
        "archive": archive,
        "archive_items": archive_items,
        "candidates": candidates,
        "candidates_truncated": candidates_truncated,
    }))
}

/// Recognizes a ready Arca archive: manifest and locks are only read.
fn describe_archive(root: &Path) -> (Option<Value>, Vec<Value>) {
    if !Manifest::path(root).is_file() {
        return (None, Vec::new());
    }
    let manifest = match Manifest::load(root) {
        Ok(manifest) => manifest,
        Err(err) => {
            return (
                Some(json!({
                    "manifest": true,
                    "valid": false,
                    "adoptable": false,
                    "errors": [format!("{err:#}")],
                })),
                Vec::new(),
            )
        }
    };
    let errors = manifest.validate();
    let locks = Lock::load_all(root);
    let (locks_count, lock_bytes, lock_error, lock_map) = match locks {
        Ok(locks) => (
            locks.len(),
            locks.values().map(Lock::source_bytes).sum::<u64>(),
            Value::Null,
            locks,
        ),
        Err(err) => (0, 0, json!(format!("{err:#}")), BTreeMap::new()),
    };
    let mut items: Vec<Value> = Vec::new();
    if errors.is_empty() {
        for item in &manifest.items {
            let source = root.join(&item.target);
            let exists = source.is_dir();
            let has_files = exists && has_any_file(&source);
            let lock = lock_map.get(&item.id);
            let bytes = lock
                .map(Lock::source_bytes)
                .unwrap_or_else(|| item.expected_bytes());
            let files = lock.map(|lock| lock.files.len()).unwrap_or(0);
            items.push(json!({
                "id": item.id,
                "kind": item.kind,
                "repo": item.repo,
                "target": item.target,
                "revision": item.revision(),
                "tier": item.tier,
                "size_gb": item.size_gb,
                "bytes": bytes,
                "files": files,
                "source": display_path(&source),
                "exists": exists,
                "has_files": has_files,
                "has_lock": lock.is_some(),
                "importable": has_files,
                "selected": has_files && lock.is_some(),
            }));
        }
        items.sort_by(|left, right| {
            left.get("target")
                .and_then(Value::as_str)
                .cmp(&right.get("target").and_then(Value::as_str))
        });
    }
    (
        Some(json!({
            "manifest": true,
            "name": manifest.archive.name,
            "items": manifest.items.len(),
            "locks": locks_count,
            "lock_bytes": lock_bytes,
            "lock_error": lock_error,
            "valid": errors.is_empty(),
            "errors": errors,
            "adoptable": errors.is_empty(),
        })),
        items,
    )
}

/// True if the folder contains at least one regular file, recursively.
/// Empty folders are not importable; the check stops at the first file.
fn has_any_file(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_file() {
                return true;
            }
            if meta.is_dir() {
                stack.push(path);
            }
        }
    }
    false
}

#[derive(Default)]
struct DirStat {
    bytes: u64,
    files: usize,
    formats: BTreeMap<String, usize>,
    has_readme: bool,
    has_config: bool,
    has_weights: bool,
    has_dataset: bool,
    has_git: bool,
}

/// Adds a draft item to each candidate: id and target derived from the
/// path, without inventing repo, license or provenance. The draft is not
/// written anywhere: it always goes through human review.
fn add_proposals(root: &Path, candidates: &mut [Value]) {
    let mut ids = std::collections::HashSet::new();
    let root_name = root
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("import")
        .to_string();
    for candidate in candidates {
        let relative = candidate
            .get("relative")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string();
        let base = if relative.is_empty() {
            root_name.clone()
        } else {
            relative.clone()
        };
        let base_id = suggest_id(&base);
        let mut id = base_id.clone();
        let mut counter = 2;
        while !ids.insert(id.clone()) {
            id = format!("{base_id}-{counter}");
            counter += 1;
        }
        let kind = infer_kind(candidate, &relative, &root_name);
        let target = suggest_target(&relative, &root_name, kind);
        let bytes = candidate
            .get("bytes")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        let size_gb = (bytes as f64 / 1_000_000_000.0 * 1000.0).round() / 1000.0;
        candidate["kind"] = json!(kind);
        candidate["proposal"] = json!({
            "id": id,
            "kind": kind,
            "repo": "",
            "tier": "optional",
            "target": target,
            "size_gb": size_gb,
            "notes": "Draft from local scan: verify target, tier and provenance.",
        });
    }
}

fn infer_kind(candidate: &Value, relative: &str, root_name: &str) -> &'static str {
    for part in [root_name, relative.split('/').next().unwrap_or("")] {
        match part {
            "01_modelli" => return "model",
            "02_dataset" => return "dataset",
            "03_software" => return "git",
            _ => {}
        }
    }
    let has_weights = candidate
        .get("has_weights")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_dataset = candidate
        .get("has_dataset")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_git = candidate
        .get("has_git")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if has_dataset && !has_weights {
        "dataset"
    } else if has_git && !has_weights {
        "git"
    } else {
        "model"
    }
}

fn suggest_target(relative: &str, root_name: &str, kind: &str) -> String {
    let normalized = relative.replace('\\', "/");
    let normalized = normalized.trim_matches('/');
    let base = if normalized.is_empty() {
        root_name.to_string()
    } else {
        normalized.to_string()
    };
    let top = base.split('/').next().unwrap_or("");
    if matches!(top, "01_modelli" | "02_dataset" | "03_software") {
        base
    } else if kind == "dataset" {
        format!("02_dataset/{base}")
    } else if kind == "git" {
        format!("03_software/{base}")
    } else {
        format!("01_modelli/{base}")
    }
}

/// Windows canonical paths carry a `\\?\` prefix that confuses users and
/// string comparisons: show the plain path while keeping the same target.
fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    }
}

fn is_model_weight(name: &str) -> bool {
    name.ends_with(".safetensors")
        || name.ends_with(".gguf")
        || name.ends_with(".bin")
        || name.ends_with(".pt")
        || name.ends_with(".pth")
        || name.ends_with(".onnx")
        || name.ends_with(".h5")
        || name.ends_with(".msgpack")
        || name.ends_with(".tflite")
        || name.ends_with(".mlmodel")
        || name.ends_with(".model")
}

fn is_model_aux(name: &str) -> bool {
    name == "config.json"
        || name.starts_with("readme")
        || name == "tokenizer.json"
        || name == "tokenizer_config.json"
}

fn is_dataset_file(name: &str) -> bool {
    name.ends_with(".parquet")
        || name.ends_with(".arrow")
        || name.ends_with(".jsonl")
        || name.ends_with(".csv")
        || name.ends_with(".tsv")
        || name.ends_with(".tar")
        || name.ends_with(".gz")
        || name.ends_with(".zip")
}

fn suggest_id(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
    let out = out.trim_matches(['-', '.', '_']).to_string();
    if out.is_empty() {
        "import".to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::display_path;
    use std::path::Path;

    #[test]
    fn strips_windows_extended_prefix_for_display() {
        assert_eq!(display_path(Path::new(r"\\?\C:\models")), r"C:\models");
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\server\share")),
            r"\\server\share"
        );
        assert_eq!(display_path(Path::new("/models")), "/models");
    }
    use super::*;

    fn unique_dir(name: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("arca-scan-{name}-{}-{stamp}", std::process::id()))
    }

    #[test]
    fn detects_an_existing_arca_archive() {
        let base = unique_dir("archive");
        std::fs::create_dir_all(&base).unwrap();
        let mut manifest = Manifest::empty(&base, "Legacy");
        manifest.save(&base).unwrap();
        let result = scan(&base, 3, 100).unwrap();
        assert_eq!(result["archive"]["name"], json!("Legacy"));
        assert_eq!(result["archive"]["adoptable"], json!(true));
        assert_eq!(result["archive"]["items"], json!(0));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn plain_folder_is_not_an_archive() {
        let base = unique_dir("plain");
        std::fs::create_dir_all(&base).unwrap();
        let result = scan(&base, 3, 100).unwrap();
        assert!(result["archive"].is_null());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn candidates_get_draft_id_and_target() {
        let base = unique_dir("proposals");
        let standard = base.join("01_modelli/vendor/model");
        std::fs::create_dir_all(&standard).unwrap();
        std::fs::write(standard.join("model.safetensors"), vec![1u8; 128]).unwrap();
        std::fs::write(standard.join("config.json"), b"{}").unwrap();
        let external = base.join("external/model");
        std::fs::create_dir_all(&external).unwrap();
        std::fs::write(external.join("model.gguf"), vec![2u8; 64]).unwrap();
        let result = scan(&base, 4, 1000).unwrap();
        let candidates = result["candidates"].as_array().unwrap();
        let standard_candidate = candidates
            .iter()
            .find(|value| value["relative"] == json!("01_modelli/vendor/model"))
            .unwrap();
        assert_eq!(
            standard_candidate["proposal"]["target"],
            json!("01_modelli/vendor/model")
        );
        assert_eq!(
            standard_candidate["proposal"]["id"],
            json!("01_modelli-vendor-model")
        );
        assert_eq!(standard_candidate["proposal"]["kind"], json!("model"));
        assert_eq!(standard_candidate["proposal"]["tier"], json!("optional"));
        let external_candidate = candidates
            .iter()
            .find(|value| value["relative"] == json!("external/model"))
            .unwrap();
        assert_eq!(
            external_candidate["proposal"]["target"],
            json!("01_modelli/external/model")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn deep_folders_do_not_stop_the_whole_scan() {
        let base = unique_dir("deep");
        std::fs::create_dir_all(base.join("a/b/c/d/e")).unwrap();
        std::fs::write(base.join("a/b/c/d/e/too-deep.gguf"), b"x").unwrap();
        std::fs::create_dir_all(base.join("shallow/model")).unwrap();
        std::fs::write(base.join("shallow/model/model.gguf"), b"x").unwrap();
        let result = scan(&base, 2, 1000).unwrap();
        assert_eq!(result["truncated"], json!(false));
        let candidates = result["candidates"].as_array().unwrap();
        assert!(candidates
            .iter()
            .any(|value| value["relative"] == json!("shallow/model")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn detects_datasets_and_git_folders() {
        let base = unique_dir("kinds");
        std::fs::create_dir_all(base.join("data/set")).unwrap();
        std::fs::write(base.join("data/set/train.parquet"), vec![1u8; 128]).unwrap();
        std::fs::create_dir_all(base.join("code/repo/.git")).unwrap();
        std::fs::write(base.join("code/repo/README.md"), b"repo").unwrap();
        let result = scan(&base, 5, 1000).unwrap();
        let candidates = result["candidates"].as_array().unwrap();
        let dataset = candidates
            .iter()
            .find(|value| value["relative"] == json!("data/set"))
            .unwrap();
        assert_eq!(dataset["proposal"]["kind"], json!("dataset"));
        assert_eq!(dataset["proposal"]["target"], json!("02_dataset/data/set"));
        let git = candidates
            .iter()
            .find(|value| value["relative"] == json!("code/repo"))
            .unwrap();
        assert_eq!(git["proposal"]["kind"], json!("git"));
        assert_eq!(git["proposal"]["target"], json!("03_software/code/repo"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn archive_scan_lists_items_with_provenance() {
        let base = unique_dir("archive-items");
        std::fs::create_dir_all(base.join("01_modelli/vendor/model")).unwrap();
        std::fs::write(base.join("01_modelli/vendor/model/model.gguf"), b"x").unwrap();
        let mut manifest = Manifest::empty(&base, "Legacy");
        manifest.items.push(
            serde_json::from_value(json!({
                "id": "legacy-model",
                "kind": "model",
                "repo": "acme/model",
                "target": "01_modelli/vendor/model",
                "revision": "v2",
            }))
            .unwrap(),
        );
        manifest.save(&base).unwrap();
        let result = scan(&base, 3, 100).unwrap();
        let items = result["archive_items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], json!("legacy-model"));
        assert_eq!(items[0]["repo"], json!("acme/model"));
        assert_eq!(items[0]["revision"], json!("v2"));
        assert_eq!(items[0]["exists"], json!(true));
        assert_eq!(items[0]["has_files"], json!(true));
        assert_eq!(items[0]["has_lock"], json!(false));
        assert_eq!(items[0]["importable"], json!(true));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn empty_archive_item_is_not_importable() {
        let base = unique_dir("archive-empty");
        std::fs::create_dir_all(base.join("01_modelli/vendor/empty")).unwrap();
        let mut manifest = Manifest::empty(&base, "Legacy");
        manifest.items.push(
            serde_json::from_value(json!({
                "id": "empty-model",
                "kind": "model",
                "repo": "acme/empty",
                "target": "01_modelli/vendor/empty",
            }))
            .unwrap(),
        );
        manifest.save(&base).unwrap();
        let result = scan(&base, 3, 100).unwrap();
        let items = result["archive_items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["exists"], json!(true));
        assert_eq!(items[0]["has_files"], json!(false));
        assert_eq!(items[0]["importable"], json!(false));
        let _ = std::fs::remove_dir_all(&base);
    }
}
