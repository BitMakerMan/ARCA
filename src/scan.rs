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
            truncated = true;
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
            if meta.is_dir() {
                stack.push((path, depth + 1));
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            total_bytes += meta.len();
            total_files += 1;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !is_model_file(&name) {
                continue;
            }
            let candidate_dir = path.parent().unwrap_or(&root).to_path_buf();
            let stat = dirs.entry(candidate_dir).or_default();
            stat.bytes += meta.len();
            stat.files += 1;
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

    let mut candidates: Vec<Value> = dirs
        .into_iter()
        .map(|(dir, stat)| {
            let relative = dir
                .strip_prefix(&root)
                .map(|p| p.display().to_string().replace('\\', "/"))
                .unwrap_or_default();
            json!({
                "path": dir.display().to_string(),
                "relative": relative,
                "bytes": stat.bytes,
                "files": stat.files,
                "formats": stat.formats,
                "has_readme": stat.has_readme,
                "has_config": stat.has_config,
            })
        })
        .collect();
    candidates.sort_by_key(|value| {
        std::cmp::Reverse(value.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0))
    });
    candidates.truncate(120);
    add_proposals(&root, &mut candidates);

    let archive = describe_archive(&root);

    Ok(json!({
        "root": root.display().to_string(),
        "read_only": true,
        "max_depth": max_depth,
        "total_bytes": total_bytes,
        "total_files": total_files,
        "truncated": truncated,
        "archive": archive,
        "candidates": candidates,
    }))
}

/// Recognizes a ready Arca archive: manifest and locks are only read.
fn describe_archive(root: &Path) -> Option<Value> {
    if !Manifest::path(root).is_file() {
        return None;
    }
    let manifest = match Manifest::load(root) {
        Ok(manifest) => manifest,
        Err(err) => {
            return Some(json!({
                "manifest": true,
                "valid": false,
                "adoptable": false,
                "errors": [format!("{err:#}")],
            }))
        }
    };
    let errors = manifest.validate();
    let locks = Lock::load_all(root);
    let (locks_count, lock_bytes, lock_error) = match locks {
        Ok(locks) => (
            locks.len(),
            locks.values().map(Lock::source_bytes).sum::<u64>(),
            Value::Null,
        ),
        Err(err) => (0, 0, json!(format!("{err:#}"))),
    };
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
    }))
}

#[derive(Default)]
struct DirStat {
    bytes: u64,
    files: usize,
    formats: BTreeMap<String, usize>,
    has_readme: bool,
    has_config: bool,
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
        let target = suggest_target(&relative, &root_name);
        let bytes = candidate
            .get("bytes")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        let size_gb = (bytes as f64 / 1_000_000_000.0 * 1000.0).round() / 1000.0;
        candidate["proposal"] = json!({
            "id": id,
            "kind": "manual",
            "repo": "",
            "tier": "optional",
            "target": target,
            "size_gb": size_gb,
            "notes": "Draft from local scan: verify target, tier and provenance.",
        });
    }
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

fn suggest_target(relative: &str, root_name: &str) -> String {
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
    } else {
        format!("01_modelli/{base}")
    }
}

fn is_model_file(name: &str) -> bool {
    name.ends_with(".safetensors")
        || name.ends_with(".gguf")
        || name.ends_with(".bin")
        || name.ends_with(".pt")
        || name.ends_with(".pth")
        || name.ends_with(".onnx")
        || name.ends_with(".h5")
        || name.ends_with(".msgpack")
        || name == "config.json"
        || name.starts_with("readme")
        || name == "tokenizer.json"
        || name == "tokenizer_config.json"
        || name.ends_with(".model")
}

#[cfg(test)]
mod tests {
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
        assert_eq!(standard_candidate["proposal"]["kind"], json!("manual"));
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
}
