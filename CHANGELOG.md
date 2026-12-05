# Changelog

## 0.1.2
- Fix: `fay` no longer reports a conflict where plain `git merge` merges cleanly (a change made identically on both sides, e.g. Flask `ctx.py`).
- Add: `FAY_DEBUG=1` (stderr) or `FAY_DEBUG=/path/to/log` records why each file fell back to a normal conflict.
- Change: line-level merging now uses `git merge-file` first; AST merging is tried only on conflicts.

## 0.1.1
- Fix: imports are no longer hoisted above `package`, `'use client'`, docstrings or inner attributes; such files now fall back to a normal conflict when the prefix changes.
- Fix: an import or unnamed statement edited on both branches now conflicts instead of being duplicated.
- Fix: JSON files with comments or non-2-space indentation fall back to a normal conflict instead of being rewritten.
- Add: `fay` is now a real second binary (`cargo install` provides both `fay` and `git-fay`).
- Add: Linux aarch64 builds and SHA-256 verification in `install.sh`.

## 0.1.0
- Initial release.
