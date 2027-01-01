# Contribute to ChiBeChi

Thank you for your help. ChiBeChi has one maintainer, so small and clear changes are the easiest to review.

Follow the [Code of Conduct](CODE_OF_CONDUCT.md) in issues, pull requests (PRs) and comments.

## Before you start

- **Small fix**, such as a bug or a spelling mistake: open a PR directly.
- **Large work**, such as a new feature or a new page: [open an issue](https://github.com/mohokh67/chibechi/issues) first. Wait until the maintainer agrees with the idea, so that you do not build something that will not be merged.

[The spec](https://github.com/mohokh67/chibechi/issues/1) tells you what ChiBeChi does and does not do. [docs/adr](docs/adr) has the decisions behind it, with the reasons.

## What you need

- **For the app:** an Apple Silicon Mac with macOS 14 or later, Rust, and the Xcode Command Line Tools. You do not need the full Xcode.
- **For the core only** (`crates/core`): Linux with Rust and the SQLite development files (`libsqlite3-dev` on Ubuntu) is sufficient. Linux cannot build the app.

The checks use the Rust version in `RUST_TOOLCHAIN` in [ci.yml](.github/workflows/ci.yml). Another version can give other results.

## Build and run

1. Fork the repository, and clone your fork.
2. Run `cargo run -p chibechi`. The first build takes several minutes.

A copy that you build with `cargo` does not use the Helper, so it runs in Limited Mode. To work on the Helper, you need a signed app: see [The Helper](README.md#the-helper).

## Make the change

- Follow [CODING_STANDARDS.md](CODING_STANDARDS.md).
- Use the terms in [GLOSSARY.md](GLOSSARY.md) in names, tests, texts and docs.
- See the crates and the rules for every change in [AGENTS.md](AGENTS.md). It also tells you which file in `docs/agents/` to read for each part of the code.
- Do not add personal data, secrets or signing files. Recorded Samples hold the names, paths and users of your Processes, so remove these first: [Tests](README.md#tests) tells you how.

Write commit messages in the [Conventional Commits](https://www.conventionalcommits.org/) format. The scope is optional. Two examples from this repository:

```text
feat(settings): let the user pick ChiBeChi's icon
docs(release): name the Rust version for a release by hand
```

## Run the checks

Run this script on a Mac before you open a PR:

```sh
scripts/ci-local.sh
```

It checks the format, runs clippy and runs all tests. One test measures the CPU use of ChiBeChi for 60 seconds, so do not run other heavy work at the same time.

To correct the format, run this command:

```sh
cargo fmt --all
```

If you change a shell script, also run `shellcheck scripts/*.sh`. To install it on a Mac, run `brew install shellcheck`.

If you work on Linux, run these commands instead:

```sh
cargo fmt --all --check
cargo clippy -p chibechi-core --all-targets --locked -- -D warnings
cargo test -p chibechi-core --locked
```

## Open a pull request

The `main` branch accepts changes only through a PR.

1. Make a branch in your fork.
2. Push your commits to it.
3. Open a **draft** PR to `main`. Tell what you changed and why. If there is an issue, add a link to it.
4. When the work is complete, select **Ready for review**.

GitHub runs the checks on your PR, and again after each push. The maintainer must approve each run for a PR from an outside contributor. Thus the checks do not start immediately.

- `ci` runs on Linux. It must pass before the PR can be merged.
- `ci-mac` runs on a Mac and builds the app. Sometimes GitHub has no Mac free and cancels it after 15 minutes. That is not a fault in your change.

## License

ChiBeChi has the GNU General Public License, version 3 or later ([LICENSE](LICENSE)). When you send a contribution, you agree that it has the same license.
