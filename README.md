# git-fay (`fay`)

[[https://github.com/Vicious-Cycle/git-fay/actions/workflows/ci.yml/badge.svg]](https://github.com/Vicious-Cycle/git-fay/actions/workflows/ci.yml)
[[https://img.shields.io/github/v/release/Vicious-Cycle/git-fay]](https://github.com/Vicious-Cycle/git-fay/releases/latest)
[[https://img.shields.io/badge/License-MIT-blue.svg]](LICENSE)



**Zero-conflict, AST-aware Git merge driver written in Rust.**

Stop fixing pointless `import`, `package.json`, and adjacent-function merge conflicts by hand—especially when parallel branches or AI coding agents touch the same files.

`fay` plugs directly into Git's native `merge` driver interface (`merge=fay`). You keep using `git merge`, `git rebase`, and `git pull` normally while `fay` resolves structural conflicts in milliseconds.

## Install

### Linux & macOS (one-line installer)

```sh
curl -fsSL https://raw.githubusercontent.com/Vicious-Cycle/git-fay/main/install.sh(https://raw.githubusercontent.com/Vicious-Cycle/git-fay/main/install.sh) | sh
```

### Windows & Prebuilt Binaries

Download the latest archive from [GitHub Releases](https://github.com/Vicious-Cycle/git-fay/releases/latest) (`~1.9 MB` single binary, zero runtime dependencies).

## Quick Start

```sh
# Inside any Git repository
fay init

# Verify Git config and .gitattributes
fay doctor
```

You can invoke the CLI as `fay`, `git-fay`, or `git fay`.

## Before vs. After

When two branches both add an import and a new function at the bottom of `app.ts` (or add different dependencies to `package.json`):

**Standard `git merge`:**

```ts
<<<<<<< HEAD
import { auth } from './auth';
=======
import { logger } from './logger';
>>>>>>> feature/b
```

**With `git-fay`:**

```ts
import { core } from './core';
import { auth } from './auth';
import { logger } from './logger';
```

Both imports, both functions, and both `package.json` keys are merged cleanly with **exit code 0**.

## Supported Languages

Powered by official **Tree-sitter** grammars:

| Language | Extensions | What `fay` resolves |
| :--- | :--- | :--- |
| TypeScript / TSX | `.ts`, `.tsx` | Imports, exports, top-level functions, types, classes |
| JavaScript | `.js`, `.jsx`, `.mjs`, `.cjs` | Imports, exports, top-level declarations |
| Python | `.py` | `import` / `from ... import`, functions, classes |
| Rust | `.rs` | `use` declarations, top-level items |
| Go | `.go` | `import` declarations, top-level functions & types |
| JSON | `.json` | Recursive key-level object merging (`package.json`, `tsconfig.json`) |

## Safety Guarantee (Fail-Safe)

`fay` **never guesses**.
1. Fast-path byte checks handle identical or one-sided edits immediately.
2. Standard 3-way merge runs first to preserve formatting when there is no line conflict.
3. On conflict, `fay` parses all three versions with Tree-sitter and resolves **only 100% deterministic structural edits**.
4. If two branches modify the exact same line inside a function or the same JSON key to different values, `fay` safely falls back to standard Git conflict markers (`exit 1`).

## Commands

- `fay init` — Configure `.git/config` and `.gitattributes` for the current repo (`--global` for `~/.gitconfig`)
- `fay doctor` — Check `git`, `merge.fay.driver`, and `.gitattributes`
- `fay uninstall` — Cleanly remove `git-fay` configuration from the repo (or `--global`)

## License

MIT
