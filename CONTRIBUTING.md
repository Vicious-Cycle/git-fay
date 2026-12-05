# Contributing

1. Fork and create a branch.
2. Run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and `cargo test --all-targets`.
3. Add a test for every new merge rule. The golden rule: when in doubt, return a normal Git conflict instead of guessing.
4. Open a pull request.
