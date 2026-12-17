# Contributing

Open an issue first for a large change, thus we can agree on the shape
before you write it. Small fixes can go straight to a pull request.

## Build and check

With Rust 1.88 or later:

```sh
cargo build
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

CI runs the last three on Linux, macOS, and Windows. All must pass.

Screen tests use [insta](https://insta.rs) snapshots in `src/snapshots/`.
When a change to the screen is on purpose, update them with
`cargo insta review`.

## Rules for the code

- Reads use gitoxide, in `src/git/`. Writes go to the `git` command, thus
  hooks, credentials, and signing keys continue to work.
- Git work runs on worker threads. The screen never waits for git.
- No processor time when no key is pressed and no file changes.
- Do not add a dependency for what a few lines can do.
- Write comments in short, plain sentences
  ([Simplified Technical English](https://www.asd-ste100.org)).

## Commits

One line: a prefix, then a short summary in the imperative. No body.

```
feat: draw the commit graph
fix: stop the threads of a worktree you leave
```

Prefixes: `feat`, `fix`, `perf`, `test`, `docs`, `chore`, `ci`.
