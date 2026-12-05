# Changelog

## 0.1.1
- Fix: imports are no longer hoisted above `package`, `'use client'`, docstrings or inner attributes; such files now fall back to a normal conflict when the prefix changes.
- Fix: an import or unnamed statement edited on both branches now conflicts instead of being duplicated.
- Fix: JSON files with comments or non-2-space indentation fall back to a normal conflict instead of being rewritten.
- Add: `fay` is now a real second binary (`cargo install` provides both `fay` and `git-fay`).
- Add: Linux aarch64 builds and SHA-256 verification in `install.sh`.

## 0.1.0
- Initial release.
