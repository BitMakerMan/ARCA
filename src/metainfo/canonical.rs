use super::{MetainfoError, Result};
use crate::archive::FileEntry;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalLayout {
    pub files: Vec<CanonicalFile>,
    pub total_bytes: u64,
}

pub fn normalize_path(raw: &str) -> Result<String> {
    let replaced = raw.replace('\\', "/");
    if replaced.starts_with('/') {
        return Err(MetainfoError::AbsolutePath);
    }
    let mut chars = replaced.chars();
    if let (Some(first), Some(':')) = (chars.next(), chars.next()) {
        if first.is_ascii_alphabetic() {
            return Err(MetainfoError::AbsolutePath);
        }
    }
    let mut components: Vec<&str> = Vec::new();
    for component in replaced.split('/') {
        match component {
            "" | "." => {}
            ".." => return Err(MetainfoError::PathTraversal),
            other => components.push(other),
        }
    }
    if components.is_empty() {
        return Err(MetainfoError::EmptyPath);
    }
    Ok(components.join("/"))
}

pub fn canonical_layout(entries: &[FileEntry]) -> Result<CanonicalLayout> {
    let mut files = Vec::with_capacity(entries.len());
    let mut total_bytes = 0u64;
    for entry in entries {
        let path = normalize_path(&entry.path)?;
        total_bytes = total_bytes
            .checked_add(entry.size)
            .ok_or(MetainfoError::SizeOverflow)?;
        files.push(CanonicalFile {
            path,
            size: entry.size,
        });
    }
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    for window in files.windows(2) {
        if window[0].path == window[1].path {
            return Err(MetainfoError::DuplicatePath(window[0].path.clone()));
        }
    }
    let mut seen: HashMap<String, &str> = HashMap::with_capacity(files.len());
    for file in &files {
        let folded = file.path.to_lowercase();
        if let Some(previous) = seen.get(&folded) {
            return Err(MetainfoError::CaseCollision(
                (*previous).to_string(),
                file.path.clone(),
            ));
        }
        seen.insert(folded, &file.path);
    }
    Ok(CanonicalLayout { files, total_bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            size,
            sha256: String::new(),
        }
    }

    #[test]
    fn normalizes_separators_and_dot_components() {
        assert_eq!(normalize_path("a\\b/c").unwrap(), "a/b/c");
        assert_eq!(normalize_path("./a//./b/").unwrap(), "a/b");
        assert_eq!(normalize_path("a\\\\b").unwrap(), "a/b");
    }

    #[test]
    fn rejects_parent_components() {
        assert!(matches!(
            normalize_path("a/../b"),
            Err(MetainfoError::PathTraversal)
        ));
        assert!(matches!(
            normalize_path(r"..\x"),
            Err(MetainfoError::PathTraversal)
        ));
    }

    #[test]
    fn rejects_absolute_and_rooted_paths() {
        for raw in ["/etc/passwd", r"C:\x", "C:/x", r"\\server\share", "/"] {
            assert!(
                matches!(normalize_path(raw), Err(MetainfoError::AbsolutePath)),
                "{raw} should be absolute"
            );
        }
    }

    #[test]
    fn rejects_empty_results() {
        for raw in ["", ".", "./", "/./"] {
            assert!(
                matches!(normalize_path(raw), Err(MetainfoError::AbsolutePath))
                    || matches!(normalize_path(raw), Err(MetainfoError::EmptyPath)),
                "{raw} should be empty"
            );
        }
    }

    #[test]
    fn preserves_case_and_utf8() {
        assert_eq!(
            normalize_path("Modèles/README.MD").unwrap(),
            "Modèles/README.MD"
        );
        assert_eq!(normalize_path("Été/ÉTÉ").unwrap(), "Été/ÉTÉ");
    }

    #[test]
    fn order_is_independent_of_input_order() {
        let a = entry("b.txt", 2);
        let b = entry("a.txt", 3);
        let c = entry("dir/c.txt", 1);
        let forward = canonical_layout(&[a.clone(), b.clone(), c.clone()]).unwrap();
        let reverse = canonical_layout(&[c, b, a]).unwrap();
        assert_eq!(forward, reverse);
        let paths: Vec<&str> = forward
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(paths, ["a.txt", "b.txt", "dir/c.txt"]);
        assert_eq!(forward.total_bytes, 6);
    }

    #[test]
    fn order_uses_utf8_bytes() {
        let layout =
            canonical_layout(&[entry("é.txt", 1), entry("z.txt", 1), entry("A.txt", 1)]).unwrap();
        let paths: Vec<&str> = layout.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["A.txt", "z.txt", "é.txt"]);
    }

    #[test]
    fn rejects_duplicate_paths_after_normalization() {
        let result = canonical_layout(&[entry("a/b", 1), entry("a\\b", 1)]);
        assert!(matches!(result, Err(MetainfoError::DuplicatePath(_))));
    }

    #[test]
    fn rejects_case_insensitive_collisions() {
        let result = canonical_layout(&[entry("Readme.md", 1), entry("README.md", 1)]);
        assert!(matches!(result, Err(MetainfoError::CaseCollision(_, _))));
    }

    #[test]
    fn sums_sizes_including_empty_files() {
        let layout = canonical_layout(&[entry("a", 0), entry("b", 5), entry("c", 0)]).unwrap();
        assert_eq!(layout.total_bytes, 5);
    }
}
