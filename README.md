# git-fay (`fay`)

Zero-conflict, AST-aware Git merge driver written in Rust.

`fay` plugs directly into Git's native custom merge driver interface (`merge=fay`), so you keep using `git merge`, `git rebase`, and `git pull` as usual while `fay` eliminates trivial and structural conflicts under the hood.

## Quick Start

```bash
# Inside your Git repository
git fay init

# Verify installation and Git config
git fay doctor
```

(You can invoke the binary as `git-fay`, `git fay`, or `fay`.)

## How It Works

1. `git fay init` registers `merge.fay.driver` in `.git/config` and adds `merge=fay` rules to `.gitattributes`.
2. Whenever Git merges supported files, it invokes `git-fay merge-driver %O %A %B %L %P`.
3. `fay` runs fast-path checks, preserves line endings and binary safety, and cleanly merges changes (with a fail-safe fallback to standard conflict markers whenever human review is required).

## Roadmap

- **Phase 1 (Current):** CLI (`init`, `uninstall`, `doctor`, `merge-driver`), safe 3-way merge core, CI & multi-OS release pipeline.
- **Phase 2:** Tree-sitter AST resolution for TypeScript/JS, Python, Rust, Go, and JSON (import deduplication, function reordering, object key merging).
- **Phase 3:** `fay diff` structural diff viewer and Homebrew / `crates.io` distribution.

## License

MIT
