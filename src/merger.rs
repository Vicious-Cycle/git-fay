use crate::ast_merge;
use anyhow::{Context, Result};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, PartialEq, Eq)]
pub enum MergeResult {
    Clean(Vec<u8>),
    Conflict(Vec<u8>),
}

/// Normalize CRLF line endings to LF for deterministic merging.
fn normalize_lf(input: &str) -> String {
    if input.contains("\r\n") {
        input.replace("\r\n", "\n")
    } else {
        input.to_string()
    }
}

/// Restore CRLF line endings if the current branch (`ours`) originally used CRLF.
fn restore_line_endings(merged: String, use_crlf: bool) -> String {
    if use_crlf {
        merged.replace('\n', "\r\n")
    } else {
        merged
    }
}

/// Pure in-memory 3-way merge.
/// 1. Fast-path byte equality checks
/// 2. Binary / non-UTF-8 safety
/// 3. Standard line-level 3-way merge via `diffy`
/// 4. On line conflict, invokes Tree-sitter AST semantic merge (if file extension is supported)
/// 5. Fail-safe fallback to standard conflict markers if true semantic conflict exists
pub fn merge_bytes(
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    file_path: Option<&Path>,
) -> MergeResult {
    if ours == theirs {
        return MergeResult::Clean(ours.to_vec());
    }
    if ours == base {
        return MergeResult::Clean(theirs.to_vec());
    }
    if theirs == base {
        return MergeResult::Clean(ours.to_vec());
    }

    let (Ok(base_str), Ok(ours_str), Ok(theirs_str)) = (
        std::str::from_utf8(base),
        std::str::from_utf8(ours),
        std::str::from_utf8(theirs),
    ) else {
        return MergeResult::Conflict(ours.to_vec());
    };

    let use_crlf = ours_str.contains("\r\n");
    let base_norm = normalize_lf(base_str);
    let ours_norm = normalize_lf(ours_str);
    let theirs_norm = normalize_lf(theirs_str);

    match diffy::merge(&base_norm, &ours_norm, &theirs_norm) {
        Ok(merged) => MergeResult::Clean(restore_line_endings(merged, use_crlf).into_bytes()),
        Err(conflicted) => {
            if let Some(ast_merged) =
                ast_merge::try_ast_merge(&base_norm, &ours_norm, &theirs_norm, file_path)
            {
                MergeResult::Clean(restore_line_endings(ast_merged, use_crlf).into_bytes())
            } else {
                MergeResult::Conflict(restore_line_endings(conflicted, use_crlf).into_bytes())
            }
        }
    }
}

/// AST-only merge attempt (no line-level merge first). Returns the merged bytes
/// when the structural merge is unambiguous.
pub fn ast_only(
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    file_path: Option<&Path>,
) -> Option<Vec<u8>> {
    let (Ok(base_str), Ok(ours_str), Ok(theirs_str)) = (
        std::str::from_utf8(base),
        std::str::from_utf8(ours),
        std::str::from_utf8(theirs),
    ) else {
        ast_merge::debug_log("reason: file is not valid UTF-8");
        return None;
    };
    let use_crlf = ours_str.contains("\r\n");
    let merged = ast_merge::try_ast_merge(
        &normalize_lf(base_str),
        &normalize_lf(ours_str),
        &normalize_lf(theirs_str),
        file_path,
    )?;
    Some(restore_line_endings(merged, use_crlf).into_bytes())
}

/// Line-level 3-way merge using Git's own algorithm (`git merge-file`), so that
/// fay never conflicts where plain Git would have merged cleanly.
/// Returns `(clean, output)`, or `None` if `git merge-file` is unavailable or failed.
fn git_merge_file(
    base: &Path,
    ours: &Path,
    theirs: &Path,
    marker_size: usize,
) -> Option<(bool, Vec<u8>)> {
    let marker_arg = format!("--marker-size={marker_size}");
    let output = Command::new("git")
        .args([
            "merge-file",
            "-p",
            marker_arg.as_str(),
            "-L",
            "ours",
            "-L",
            "base",
            "-L",
            "theirs",
        ])
        .arg(ours)
        .arg(base)
        .arg(theirs)
        .output()
        .ok()?;
    match output.status.code() {
        Some(0) => Some((true, output.stdout)),
        Some(n) if (1..=127).contains(&n) => Some((false, output.stdout)),
        _ => None,
    }
}

/// Resolves the parts of a `git merge-file` conflict that plain `git merge` would
/// have resolved on its own. `git merge-file` merges neighbouring hunks more
/// aggressively than `git merge`, so a change made identically on both sides can
/// show up as a conflict. For every conflict hunk, lines that are identical on both
/// sides at its start or end are moved out of the hunk, and a hunk whose two sides
/// end up identical is replaced by that text.
/// Returns the rewritten output and the number of conflicts that remain, or `None`
/// if the markers cannot be parsed unambiguously.
fn resolve_identical_hunks(conflicted: &[u8], marker_size: usize) -> Option<(Vec<u8>, usize)> {
    let m = marker_size.max(1);
    let open = b"<".repeat(m);
    let mid = b"=".repeat(m);
    let close = b">".repeat(m);
    let base_mark = b"|".repeat(m);
    let is_marker = |line: &[u8], mark: &[u8]| -> bool {
        let body = line.strip_suffix(b"\n").unwrap_or(line);
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        body.starts_with(mark) && (body.len() == mark.len() || body[mark.len()] == b' ')
    };

    let mut out: Vec<u8> = Vec::with_capacity(conflicted.len());
    let mut remaining = 0usize;
    let mut lines = conflicted.split_inclusive(|&b| b == b'\n').peekable();
    while let Some(line) = lines.next() {
        if !is_marker(line, &open) {
            out.extend_from_slice(line);
            continue;
        }
        let mut ours: Vec<&[u8]> = Vec::new();
        let mut theirs: Vec<&[u8]> = Vec::new();
        let open_line = line;
        let mut mid_line: &[u8] = &mid;
        let mut raw: Vec<&[u8]> = vec![line];
        let mut section = 0u8; // 0 = ours, 1 = base (diff3), 2 = theirs
        let mut closing: Option<&[u8]> = None;
        for l in lines.by_ref() {
            raw.push(l);
            if is_marker(l, &open) {
                return None;
            }
            if section == 0 && is_marker(l, &base_mark) {
                section = 1;
            } else if section < 2 && is_marker(l, &mid) {
                mid_line = l;
                section = 2;
            } else if section == 2 && is_marker(l, &close) {
                closing = Some(l);
                break;
            } else if section == 0 {
                ours.push(l);
            } else if section == 2 {
                theirs.push(l);
            }
        }
        let closing = closing?;
        if section == 2 && raw.iter().any(|l| is_marker(l, &base_mark)) && ours != theirs {
            // diff3-style hunk that really differs: keep it verbatim, base section included.
            remaining += 1;
            for l in raw {
                out.extend_from_slice(l);
            }
            continue;
        }
        let prefix = ours
            .iter()
            .zip(theirs.iter())
            .take_while(|(a, b)| a == b)
            .count();
        for l in &ours[..prefix] {
            out.extend_from_slice(l);
        }
        let (ours, theirs) = (&ours[prefix..], &theirs[prefix..]);
        let suffix = ours
            .iter()
            .rev()
            .zip(theirs.iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (o_mid, t_mid) = (
            &ours[..ours.len() - suffix],
            &theirs[..theirs.len() - suffix],
        );
        if !(o_mid.is_empty() && t_mid.is_empty()) {
            remaining += 1;
            out.extend_from_slice(open_line);
            for l in o_mid {
                out.extend_from_slice(l);
            }
            out.extend_from_slice(mid_line);
            for l in t_mid {
                out.extend_from_slice(l);
            }
            out.extend_from_slice(closing);
        }
        for l in &ours[ours.len() - suffix..] {
            out.extend_from_slice(l);
        }
    }
    Some((out, remaining))
}

/// Executes the Git custom merge driver protocol:
/// Reads %O (base), %A (ours), %B (theirs), writes the merged output back to %A,
/// and returns `Ok(true)` for a clean merge (exit 0) or `Ok(false)` for a conflict (exit 1).
pub fn run_merge_driver(
    base_path: &Path,
    ours_path: &Path,
    theirs_path: &Path,
    marker_size: usize,
    file_path: Option<&Path>,
) -> Result<bool> {
    let base = fs::read(base_path)
        .with_context(|| format!("failed to read base file {}", base_path.display()))?;
    let ours = fs::read(ours_path)
        .with_context(|| format!("failed to read ours file {}", ours_path.display()))?;
    let theirs = fs::read(theirs_path)
        .with_context(|| format!("failed to read theirs file {}", theirs_path.display()))?;

    let effective_path = file_path.or(Some(ours_path));

    let result = match git_merge_file(base_path, ours_path, theirs_path, marker_size) {
        Some((true, merged)) => MergeResult::Clean(merged),
        Some((false, conflicted)) => match resolve_identical_hunks(&conflicted, marker_size) {
            Some((merged, 0)) => MergeResult::Clean(merged),
            refined => match ast_only(&base, &ours, &theirs, effective_path) {
                Some(merged) => MergeResult::Clean(merged),
                None => MergeResult::Conflict(refined.map_or(conflicted, |(out, _)| out)),
            },
        },
        None => merge_bytes(&base, &ours, &theirs, effective_path),
    };

    let name = effective_path
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    match result {
        MergeResult::Clean(bytes) => {
            ast_merge::debug_log(&format!("-> merged {name}"));
            fs::write(ours_path, bytes).with_context(|| {
                format!("failed to write merged output to {}", ours_path.display())
            })?;
            Ok(true)
        }
        MergeResult::Conflict(bytes) => {
            ast_merge::debug_log(&format!("-> conflict {name}"));
            fs::write(ours_path, bytes).with_context(|| {
                format!("failed to write conflict output to {}", ours_path.display())
            })?;
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn test_identical_changes_merge_cleanly() {
        let base = b"fn a() {}\n";
        let ours = b"fn a() { 1 }\n";
        let theirs = b"fn a() { 1 }\n";
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Clean(ours.to_vec())
        );
    }

    #[test]
    fn test_only_theirs_changed() {
        let base = b"line1\nline2\n";
        let ours = b"line1\nline2\n";
        let theirs = b"line1\nline2_updated\n";
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Clean(theirs.to_vec())
        );
    }

    #[test]
    fn test_only_ours_changed() {
        let base = b"line1\nline2\n";
        let ours = b"line1_updated\nline2\n";
        let theirs = b"line1\nline2\n";
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Clean(ours.to_vec())
        );
    }

    #[test]
    fn test_non_overlapping_changes_merge_cleanly() {
        let base = b"line1\nline2\nline3\nline4\nline5\n";
        let ours = b"line1_ours\nline2\nline3\nline4\nline5\n";
        let theirs = b"line1\nline2\nline3\nline4\nline5_theirs\n";
        let expected = b"line1_ours\nline2\nline3\nline4\nline5_theirs\n";
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Clean(expected.to_vec())
        );
    }

    #[test]
    fn test_overlapping_changes_produce_conflict_without_ast_resolution() {
        let base = b"let x = 1;\n";
        let ours = b"let x = 2;\n";
        let theirs = b"let x = 3;\n";
        match merge_bytes(base, ours, theirs, Some(Path::new("app.ts"))) {
            MergeResult::Conflict(bytes) => {
                let text = String::from_utf8(bytes).unwrap();
                assert!(text.contains("<<<<<<<"));
                assert!(text.contains(">>>>>>>"));
            }
            MergeResult::Clean(_) => panic!("expected conflict on overlapping edits"),
        }
    }

    #[test]
    fn test_ast_resolves_conflicting_imports_and_eof_functions() {
        let base = b"import { a } from './a';\n\nfunction init() {}\n";
        let ours =
            b"import { a } from './a';\nimport { b } from './b';\n\nfunction init() {}\n\nfunction f1() {}\n";
        let theirs =
            b"import { a } from './a';\nimport { c } from './c';\n\nfunction init() {}\n\nfunction f2() {}\n";

        match merge_bytes(base, ours, theirs, Some(Path::new("index.ts"))) {
            MergeResult::Clean(bytes) => {
                let text = String::from_utf8(bytes).unwrap();
                assert!(text.contains("import { b }"));
                assert!(text.contains("import { c }"));
                assert!(text.contains("function f1()"));
                assert!(text.contains("function f2()"));
            }
            MergeResult::Conflict(_) => panic!("expected AST merge to resolve conflict"),
        }
    }

    #[test]
    fn test_crlf_preservation() {
        let base = b"a\r\nb\r\nc\r\nd\r\ne\r\n";
        let ours = b"a_1\r\nb\r\nc\r\nd\r\ne\r\n";
        let theirs = b"a\r\nb\r\nc\r\nd\r\ne_2\r\n";
        let expected = b"a_1\r\nb\r\nc\r\nd\r\ne_2\r\n";
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Clean(expected.to_vec())
        );
    }

    #[test]
    fn test_binary_file_returns_conflict_without_corruption() {
        let base = &[0x00, 0xFF, 0x10];
        let ours = &[0x00, 0xFE, 0x10];
        let theirs = &[0x00, 0xFD, 0x10];
        assert_eq!(
            merge_bytes(base, ours, theirs, None),
            MergeResult::Conflict(ours.to_vec())
        );
    }
    /// Runs the full driver on three in-memory versions inside a scratch dir.
    fn run_driver(name: &str, base: &str, ours: &str, theirs: &str) -> (bool, String) {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("fay-test-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (b, o, t) = (dir.join("base"), dir.join("ours"), dir.join("theirs"));
        fs::write(&b, base).unwrap();
        fs::write(&o, ours).unwrap();
        fs::write(&t, theirs).unwrap();
        let clean = run_merge_driver(&b, &o, &t, 7, Some(Path::new(name))).unwrap();
        let out = fs::read_to_string(&o).unwrap();
        let _ = fs::remove_dir_all(&dir);
        (clean, out)
    }

    #[test]
    fn test_driver_line_merge_matches_git_on_plain_text() {
        let base = "a\nb\nc\nd\ne\nf\ng\n";
        let ours = "A\nb\nc\nd\ne\nf\ng\n";
        let theirs = "a\nb\nc\nd\ne\nf\nG\n";
        let (clean, out) = run_driver("notes.txt", base, ours, theirs);
        assert!(clean);
        assert_eq!(out, "A\nb\nc\nd\ne\nf\nG\n");
    }

    #[test]
    fn test_driver_real_conflict_keeps_markers() {
        let (clean, out) = run_driver("notes.txt", "x\n", "y\n", "z\n");
        assert!(!clean);
        assert!(out.contains("<<<<<<<"));
        assert!(out.contains(">>>>>>>"));
    }

    #[test]
    fn test_driver_never_conflicts_where_git_merges_cleanly() {
        // Regression shape for the ctx.py case: non-overlapping edits in Python.
        let base = "def f():\n    x = 1\n    return x\n\n\ndef g():\n    y = 2\n    return y\n";
        let ours = "def f():\n    x = 10\n    return x\n\n\ndef g():\n    y = 2\n    return y\n";
        let theirs = "def f():\n    x = 1\n    return x\n\n\ndef g():\n    y = 20\n    return y\n";
        let (clean, out) = run_driver("m.py", base, ours, theirs);
        assert!(clean);
        assert!(out.contains("x = 10") && out.contains("y = 20"));
    }
    #[test]
    fn test_resolve_identical_hunks_takes_common_text() {
        let c = b"keep\n<<<<<<< ours\nsame\n=======\nsame\n>>>>>>> theirs\nend\n";
        assert_eq!(
            resolve_identical_hunks(c, 7),
            Some((b"keep\nsame\nend\n".to_vec(), 0))
        );
    }

    #[test]
    fn test_resolve_identical_hunks_trims_common_edges_only() {
        let c = b"<<<<<<< ours\nA\nx\nZ\n=======\nA\ny\nZ\n>>>>>>> theirs\n";
        let (out, left) = resolve_identical_hunks(c, 7).unwrap();
        assert_eq!(left, 1);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "A\n<<<<<<< ours\nx\n=======\ny\n>>>>>>> theirs\nZ\n"
        );
    }

    #[test]
    fn test_resolve_identical_hunks_keeps_real_conflict_and_crlf() {
        let c = b"<<<<<<< ours\r\nx\r\n=======\r\ny\r\n>>>>>>> theirs\r\n";
        assert_eq!(resolve_identical_hunks(c, 7), Some((c.to_vec(), 1)));
    }

    #[test]
    fn test_resolve_identical_hunks_rejects_broken_markers() {
        assert_eq!(resolve_identical_hunks(b"<<<<<<< ours\nx\n", 7), None);
    }

    #[test]
    fn test_driver_resolves_identical_change_on_both_sides() {
        // Both sides add the same block separated by a blank line: `git merge-file`
        // reports a conflict here, plain `git merge` does not (Flask ctx.py regression).
        let base = "a\n\nb\nc\n";
        let ours = "a\n\nX\n\nb\nc\n";
        let theirs = "a\n\nX\n\nb\nc\n";
        let (clean, out) = run_driver("same.txt", base, ours, theirs);
        assert!(clean);
        assert_eq!(out, ours);
    }
}
