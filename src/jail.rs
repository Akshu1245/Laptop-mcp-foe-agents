use crate::config::Client;
use std::path::{Component, Path, PathBuf};

/// Resolve `target` and check it sits under one of the client's jail roots.
/// Existing paths are canonicalized (resolves `..` and symlinks). For a
/// not-yet-existing target, the nearest existing ancestor is canonicalized
/// and the remainder appended, so a symlinked parent cannot smuggle the
/// final path outside the jail either.
pub fn jail_resolve(client: &Client, target: &Path) -> Result<PathBuf, String> {
    if client.no_jail {
        // Full-access client: no jail. Relative paths resolve against the
        // user's home directory so they behave the same from any cwd.
        if target.is_absolute() {
            return Ok(target.to_path_buf());
        }
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        return Ok(home.join(target));
    }
    if client.jail_roots.is_empty() {
        return Err(format!(
            "folder jail: client '{}' has no allowed_folders, path access denied",
            client.name
        ));
    }
    let absolute = if target.is_absolute() {
        target.to_path_buf()
    } else {
        // Relative paths resolve against the first jail root, never the
        // server's working directory.
        client.jail_roots[0].join(target)
    };
    let resolved = resolve_existing_ancestor(&absolute)?;
    for root in &client.jail_roots {
        if resolved.starts_with(root) {
            return Ok(resolved);
        }
    }
    Err(format!(
        "folder jail: '{}' is outside the allowed folders for client '{}'",
        target.display(),
        client.name
    ))
}

fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf, String> {
    let mut ancestor = path;
    let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(canon) = std::fs::canonicalize(ancestor) {
            let mut resolved = canon;
            for part in rest.iter().rev() {
                resolved.push(part);
            }
            return Ok(resolved);
        }
        match ancestor.file_name() {
            Some(name) => {
                rest.push(name);
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| format!("cannot resolve path '{}'", path.display()))?;
            }
            None => {
                // Reached a root or a bare `..` component.
                if ancestor.components().any(|c| c == Component::ParentDir) {
                    return Err(format!(
                        "folder jail: '{}' escapes via '..' and cannot be resolved",
                        path.display()
                    ));
                }
                return Err(format!("cannot resolve path '{}'", path.display()));
            }
        }
    }
}
