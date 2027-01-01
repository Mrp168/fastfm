use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_HISTORY: usize = 64;

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub enum UndoAction {
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    BatchRename {
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    Move {
        pairs: Vec<(PathBuf, PathBuf)>,
    },
    CreateDir {
        path: PathBuf,
    },
    Recycle {
        paths: Vec<PathBuf>,
    },
}

impl UndoAction {
    pub fn label(&self) -> String {
        match self {
            UndoAction::Rename { to, .. } => {
                let n = to
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("Rename '{n}'")
            }
            UndoAction::BatchRename { pairs } => format!("Batch rename ({} items)", pairs.len()),
            UndoAction::Move { pairs } => format!("Move ({} items)", pairs.len()),
            UndoAction::CreateDir { path } => {
                let n = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("New folder '{n}'")
            }
            UndoAction::Recycle { paths } => {
                if paths.len() == 1 {
                    let n = paths[0]
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    format!("Delete '{n}'")
                } else {
                    format!("Delete ({} items)", paths.len())
                }
            }
        }
    }
}

#[derive(Default)]
pub struct UndoHistory {
    undo_stack: Vec<UndoAction>,
    redo_stack: Vec<UndoAction>,
}

impl UndoHistory {
    pub fn push(&mut self, action: UndoAction) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(action);
    }

    pub fn undo(&mut self) -> Result<Option<String>, String> {
        let Some(action) = self.undo_stack.pop() else {
            return Ok(None);
        };
        let label = action.label();
        let res = match &action {
            UndoAction::Rename { from, to } => rename_safe(to, from),
            UndoAction::BatchRename { pairs } => {
                // Reverse order to avoid chain collisions
                for (from, to) in pairs.iter().rev() {
                    rename_safe(to, from)?;
                }
                Ok(())
            }
            UndoAction::Move { pairs } => {
                for (src, dst) in pairs.iter().rev() {
                    move_safe(dst, src)?;
                }
                Ok(())
            }
            UndoAction::CreateDir { path } => fs::remove_dir(path)
                .map_err(|e| format!("Cannot undo New Folder (folder not empty or locked): {e}")),
            UndoAction::Recycle { paths } => {
                crate::recycle::restore_most_recent_for_paths(paths).map(|_| ())
            }
        };
        match res {
            Ok(()) => {
                self.redo_stack.push(action);
                Ok(Some(format!("Undid: {label}")))
            }
            Err(e) => {
                self.undo_stack.push(action);
                Err(e)
            }
        }
    }

    pub fn redo(&mut self) -> Result<Option<String>, String> {
        let Some(action) = self.redo_stack.pop() else {
            return Ok(None);
        };
        let label = action.label();
        let res = match &action {
            UndoAction::Rename { from, to } => rename_safe(from, to),
            UndoAction::BatchRename { pairs } => {
                for (from, to) in pairs {
                    rename_safe(from, to)?;
                }
                Ok(())
            }
            UndoAction::Move { pairs } => {
                for (src, dst) in pairs {
                    move_safe(src, dst)?;
                }
                Ok(())
            }
            UndoAction::CreateDir { path } => {
                fs::create_dir(path).map_err(|e| format!("Cannot redo New Folder: {e}"))
            }
            UndoAction::Recycle { paths } => crate::ops::recycle_paths_sync(paths),
        };
        match res {
            Ok(()) => {
                self.undo_stack.push(action);
                Ok(Some(format!("Redid: {label}")))
            }
            Err(e) => {
                self.redo_stack.push(action);
                Err(e)
            }
        }
    }
}

fn rename_safe(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    if !src.exists() {
        return Err(format!("Source missing: {}", src.display()));
    }
    // Allow case-only renames on Windows; block overwriting a distinct existing file
    let case_only = src
        .to_string_lossy()
        .eq_ignore_ascii_case(&dst.to_string_lossy());
    if !case_only && dst.exists() {
        return Err(format!("Target already exists: {}", dst.display()));
    }
    fs::rename(src, dst).map_err(|e| format!("Rename failed: {e}"))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Create {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("Read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("Dir entry: {e}"))?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            copy_dir_recursive(&sp, &dp)?;
        } else {
            fs::copy(&sp, &dp).map_err(|e| format!("Copy {}: {e}", sp.display()))?;
        }
    }
    Ok(())
}

fn move_safe(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    if !src.exists() {
        return Err(format!("Source missing: {}", src.display()));
    }
    let case_only = src
        .to_string_lossy()
        .eq_ignore_ascii_case(&dst.to_string_lossy());
    if !case_only && dst.exists() {
        return Err(format!("Target already exists: {}", dst.display()));
    }
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| format!("Create parent failed: {e}"))?;
        }
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(17) => {
            if src.is_dir() {
                copy_dir_recursive(src, dst)?;
                fs::remove_dir_all(src).map_err(|er| format!("Cleanup after move failed: {er}"))
            } else {
                fs::copy(src, dst).map_err(|ec| format!("Cross-volume move copy failed: {ec}"))?;
                fs::remove_file(src).map_err(|er| format!("Cleanup after move failed: {er}"))
            }
        }
        Err(e) => Err(format!("Move failed: {e}")),
    }
}

/// Computes a new filename for a single item using either:
/// - Find/Replace: `s/old/new` (or `s/old/new/`)
/// - Pattern tokens: `{name}`, `{ext}`, `{n}`, `{n:02}`..`{n:06}`, `{upper}`, `{lower}`
pub fn apply_rename_pattern(orig_name: &str, pattern: &str, index_1based: usize) -> String {
    let pat = pattern.trim();
    if pat.is_empty() {
        return orig_name.to_string();
    }

    // Find/replace mode: s/find/replace or s/find/replace/
    if let Some(rest) = pat.strip_prefix("s/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 2 && !parts[0].is_empty() {
            return orig_name.replace(parts[0], parts[1]);
        }
    }

    let path = Path::new(orig_name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| orig_name.to_string());
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut out = pat
        .replace("{name}", &stem)
        .replace("{upper}", &stem.to_uppercase())
        .replace("{lower}", &stem.to_lowercase())
        .replace("{ext}", &ext)
        .replace("{n}", &index_1based.to_string());

    // Zero-padded counters {n:02} .. {n:06}
    for width in 2..=6usize {
        let token = format!("{{n:0{width}}}");
        if out.contains(&token) {
            let formatted = format!("{index_1based:0width$}");
            out = out.replace(&token, &formatted);
        }
    }

    // Clean trailing dot if file had no extension and user wrote `{name}_{n}.{ext}`
    if ext.is_empty() && out.ends_with('.') {
        out.pop();
    }
    out
}

/// Validates and plans a batch rename for `targets` (all in the same directory).
pub fn plan_batch_rename(
    targets: &[PathBuf],
    pattern: &str,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if targets.is_empty() {
        return Err("No items selected".into());
    }
    let mut pairs = Vec::with_capacity(targets.len());
    let mut seen_targets: HashSet<String> = HashSet::with_capacity(targets.len());
    let src_set: HashSet<String> = targets
        .iter()
        .map(|p| p.to_string_lossy().to_ascii_lowercase())
        .collect();

    for (i, src) in targets.iter().enumerate() {
        let orig_name = src
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .ok_or_else(|| "Invalid file name".to_string())?;
        let new_name = apply_rename_pattern(&orig_name, pattern, i + 1);
        if new_name.is_empty()
            || new_name.contains('\\')
            || new_name.contains('/')
            || new_name.contains(':')
            || new_name.contains('*')
            || new_name.contains('?')
            || new_name.contains('"')
            || new_name.contains('<')
            || new_name.contains('>')
            || new_name.contains('|')
        {
            return Err(format!("Invalid target name: '{new_name}'"));
        }
        let parent = src.parent().unwrap_or_else(|| Path::new(""));
        let dst = parent.join(&new_name);
        let key = dst.to_string_lossy().to_ascii_lowercase();
        if !seen_targets.insert(key.clone()) {
            return Err(format!("Duplicate target name: '{new_name}' (add {{n}} or {{n:03}})"));
        }
        if !src_set.contains(&key) && dst.exists() {
            return Err(format!("Target already exists: '{new_name}'"));
        }
        if src != &dst {
            pairs.push((src.clone(), dst));
        }
    }

    if pairs.is_empty() {
        return Err("Pattern produced no filename changes".into());
    }
    Ok(pairs)
}

/// Executes a validated batch rename plan and returns the completed pairs for UndoHistory.
pub fn execute_batch_rename(
    targets: &[PathBuf],
    pattern: &str,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let pairs = plan_batch_rename(targets, pattern)?;
    let mut done = Vec::with_capacity(pairs.len());
    for (src, dst) in pairs {
        if let Err(e) = rename_safe(&src, &dst) {
            // Roll back any already-completed renames
            for (r_src, r_dst) in done.iter().rev() {
                let _ = fs::rename(r_dst, r_src);
            }
            return Err(e);
        }
        done.push((src, dst));
    }
    Ok(done)
}

pub fn run_history_self_test() -> (bool, String) {
    let tmp = std::env::temp_dir().join(format!("fastfm_hist_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);

    let f1 = tmp.join("IMG_01.jpg");
    let f2 = tmp.join("IMG_02.jpg");
    let _ = fs::write(&f1, b"a");
    let _ = fs::write(&f2, b"b");

    // 1. Pattern & find/replace unit check
    let pat_ok = apply_rename_pattern("IMG_01.jpg", "trip_{n:03}.{ext}", 1) == "trip_001.jpg"
        && apply_rename_pattern("IMG_01.jpg", "s/IMG_/pic_/", 1) == "pic_01.jpg";

    // 2. Execute batch rename -> Undo -> Redo
    let mut hist = UndoHistory::default();
    let pairs = execute_batch_rename(&[f1.clone(), f2.clone()], "shot_{n:02}.{ext}");
    let mut undo_ok = false;
    let mut redo_ok = false;

    if let Ok(p) = pairs {
        let renamed_ok = tmp.join("shot_01.jpg").is_file() && tmp.join("shot_02.jpg").is_file();
        hist.push(UndoAction::BatchRename { pairs: p });
        if renamed_ok && hist.undo().ok().flatten().is_some() {
            undo_ok = f1.is_file() && f2.is_file();
        }
        if undo_ok && hist.redo().ok().flatten().is_some() {
            redo_ok = tmp.join("shot_01.jpg").is_file() && tmp.join("shot_02.jpg").is_file();
        }
    }

    let _ = fs::remove_dir_all(&tmp);
    let ok = pat_ok && undo_ok && redo_ok;
    (ok, format!("pattern={pat_ok} | undo={undo_ok} | redo={redo_ok}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_undo_redo_and_batch_rename() {
        let (ok, detail) = run_history_self_test();
        assert!(ok, "history self-test failed: {detail}");
    }
}

