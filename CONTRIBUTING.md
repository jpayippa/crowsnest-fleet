# Contributing to crowsnest

Thanks for helping. This page covers what you need to get a pull request merged.

## Target `dev`

Open every pull request against `dev`, not `main`.
GitHub shows `main` as the default branch, so change the base branch when you open the PR.
`main` only moves through "Release X.Y.Z" pull requests from `dev` (see "Releasing" in the README).

## Build and check locally

You need Rust 1.95 or newer.
Run the same checks CI runs before you push:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test                  # unit, render snapshot and read-only tests
```

If you changed what the UI draws, the snapshot tests fail until you accept the new output with `cargo insta review`.
Review each snapshot change and commit the updated files.

## What a pull request needs

Both `dev` and `main` are protected: changes land only through a pull request, and these four CI checks must pass:

- Format and clippy
- Test (ubuntu-latest)
- Test (macos-latest)
- Minimum Rust (1.95)

If this is your first contribution, CI does not run until a maintainer approves it, so expect a short wait before the checks start.

Update `README.md` when you change behaviour a user sees, and `GLOSSARY.md` when you add or rename a term.

## Vocabulary and context

`GLOSSARY.md` names the things crowsnest shows (worker, subagent, fleet, and the two screens).
`docs/upstream.md` explains how crowsnest relates to firstmate upstream.
Read both before a larger change so your names match.

## Reporting bugs

Open an issue on GitHub. Say what you ran, what you expected, what happened, and your OS and crowsnest version (`crowsnest --version`).
A screenshot or the terminal output helps.

## License

crowsnest is dual licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
Unless you explicitly state otherwise, any contribution you submit for inclusion in this work, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
