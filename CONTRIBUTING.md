# Contributing

Issues and pull requests are welcome.

## The tests

```sh
cargo test --all-features
```

The suite needs no service and no credential. Each provider's module tests
the request body it builds for every kind of message, and
`tests/providers.rs` runs each provider against a local HTTP server standing
in for it: the path, the credentials, and what each kind of answer becomes —
a 429 or a 5xx `Failed`, any other refusal `Refused`, silence past the
timeout `Timeout`. The README's Rust blocks are doctests (`ReadmeDoctests`
in `src/lib.rs`), so an example that no longer compiles fails the suite.

Each provider is a feature, and the crate must build, lint and pass its
tests with each alone and with none — something one provider uses and
another does not is dead code under the other:

```sh
for f in "" zoho meta mattermost testing; do
  cargo clippy --all-targets --no-default-features --features "$f" -- -D warnings
  cargo test --no-default-features --features "$f"
done
```

## A new provider

The README's [Adding a provider](README.md#adding-a-provider) walks through
one, with Zoho as the example. A provider is a feature, a module, a builder
that takes everything it needs from the caller, a `SettingsCheck` that sends
nothing, tests of its bodies and of its requests (its check's among them)
against the local server, and a line in CI's `features` matrix.

## The public API

What a caller can name is listed in `public-api/all-features.txt`, and CI
fails when the crate's API is not that list. A change to the API is a
change to the list, made on purpose:

```sh
rustup toolchain install nightly-2026-10-10 --profile minimal
cargo install cargo-public-api --version 0.52.0 --locked
cargo +nightly-2026-10-10 public-api --all-features -s > public-api/all-features.txt
```

## The README

`scripts/check-links.sh` checks every link the documents and the rustdoc
comments make into the repository, anchors included, against the tree, with
no network; it needs [lychee](https://lychee.cli.rs).

## What CI checks

`.github/workflows/ci.yml`, on every pull request and every push to main:

- **lint** — `cargo fmt --check`; `cargo clippy -D warnings` with every
  feature; the docs with `-D warnings`.
- **features** — clippy and the tests with no feature, and with each
  provider alone.
- **dependencies** — `cargo deny check` (advisories, licenses, sources and
  unmaintained crates anywhere in the graph; `deny.toml`); **unused** —
  `cargo machete`. A scheduled workflow (`advisories.yml`) runs the
  advisories check daily, on days nothing is pushed, and Dependabot proposes
  the new versions of the actions and the crates.
- **workflows** — zizmor over `.github/`: every action pinned to a commit,
  no token left behind by a checkout, no expression injected into a script.
- **test** — the suite with every feature.
- **public-api** — the API against `public-api/`.
- **msrv** — the crate builds on Rust 1.85.
- **links** — every link into the repository resolves.
- **package** — `cargo package`, the tarball built as crates.io will.
