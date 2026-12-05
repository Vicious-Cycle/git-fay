# git-fay (`fay`)

[![CI](https://github.com/Vicious-Cycle/git-fay/actions/workflows/ci.yml/badge.svg)](https://github.com/Vicious-Cycle/git-fay/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Vicious-Cycle/git-fay)](https://github.com/Vicious-Cycle/git-fay/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Stop resolving `import` and `package.json` conflicts by hand.**
`fay` is a Git merge driver that merges them automatically, and falls back to a normal Git conflict whenever it isn't sure.

<!-- TODO: add demo.gif here (10-15s: two branches, `git merge`, conflict vs. fay) -->

Two branches (or two AI coding agents) both add an import and a function to the same file? Plain Git stops. `fay` keeps both:

**Plain `git merge`:**

```ts
<<<<<<< HEAD
import { auth } from './auth';
=======
import { logger } from './logger';
>>>>>>> feature/b
```

**With `fay`:**

```ts
import { core } from './core';
import { auth } from './auth';
import { logger } from './logger';
```

~1.9 MB single binary. No runtime dependencies besides `git`. You keep using `git merge`, `git rebase` and `git pull` as usual.

## Install

**Linux & macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/Vicious-Cycle/git-fay/main/install.sh | sh
```

**Windows & other platforms:** download the archive from [GitHub Releases](https://github.com/Vicious-Cycle/git-fay/releases/latest).

**From source:**

```sh
cargo install --locked --git https://github.com/Vicious-Cycle/git-fay
```

## Use

```sh
cd your-repo
fay init      # registers the merge driver and updates .gitattributes
fay doctor    # checks that everything is wired up
```

That's it. The next conflict in a supported file is resolved for you. Undo with `fay uninstall`.

## What it merges

| Language | Files | Resolved automatically |
| :--- | :--- | :--- |
| TypeScript / JavaScript | `.ts` `.tsx` `.js` `.jsx` `.mjs` `.cjs` | imports, top-level declarations |
| Python | `.py` | imports, top-level functions and classes |
| Rust | `.rs` | `use` declarations, top-level items |
| Go | `.go` | imports, top-level functions and types |
| JSON | `.json` | object keys, recursively (`package.json`, ...) |

Built on Tree-sitter grammars.

## It never guesses

1. If one side didn't change, or both sides made the same change, nothing special happens.
2. Otherwise Git's normal line merge runs first.
3. Only if that conflicts does `fay` parse all three versions and merge *unambiguous* structural additions.
4. In any doubt, you get the standard conflict markers and exit code 1, exactly as without `fay`.

"Doubt" includes: the same line or JSON key edited on both sides, the same import edited on both sides, code that appears between imports, a changed `package` / `'use client'` / docstring header, JSON with comments or non-2-space indentation, and files that don't parse.

### How well does it hold up?

We took 156 real Python files from two open-source repositories and, for each, created two branches that each add an import and a function in the same spot, then merged them:

| Outcome | Files |
| :--- | ---: |
| Merged cleanly (valid, both additions present, docstring intact) | 144 |
| Fell back to a normal conflict | 12 |
| Produced wrong or invalid output | **0** |

This is a synthetic stress test (Python only, additive changes). The unit tests and an end-to-end CI test cover TypeScript, Go, Rust and JSON. [Open an issue](../../issues) if you find a merge that went wrong.

## Known limitations

- When both branches add new top-level declarations, the other branch's additions are placed after the current branch's declarations, so top-level order can differ from a manual merge.
- Only top-level structure is merged. Edits inside the same function body are left to Git.

## Commands

| Command | What it does |
| :--- | :--- |
| `fay init [--global]` | Configure Git and `.gitattributes` for this repo (or globally) |
| `fay doctor` | Check `git`, `merge.fay.driver` and `.gitattributes` |
| `fay uninstall [--global]` | Remove the configuration |

`fay`, `git-fay` and `git fay` all work.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). The golden rule: when in doubt, return a conflict instead of guessing.

## License

MIT
