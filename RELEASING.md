# Releasing

`magic_channels` is released by one click: **Actions → Release → Run
workflow** on `main`, with the version. `.github/workflows/release.yml`
then:

1. sets the version in `Cargo.toml` and the lockfile and dates the
   changelog's unreleased entry (`scripts/set-version.sh`), in the working
   tree only, and packs and verifies the crate at it;
2. runs CI on the commit released — the tree before the version is set; the
   version's own change is verified by step 1's `cargo package`, which
   builds the crate from its tarball;
3. waits for a maintainer to approve the `release` environment, then
   publishes the crate;
4. only once crates.io took the release, commits `release: v<version>` on
   the commit released, tags it `v<version>`, pushes the tag, and moves
   `main` to it.

*Dry run* does steps 1 and 2 and publishes, commits and tags nothing.
Nothing is published from a workstation.

Before the click, the changelog's entry for the release is written: an
`## <version> — unreleased` (or `## Unreleased`) heading the release dates.
It says, for a caller upgrading, what in the API changed (the difference in
`public-api/`), and any change in how a failure is classified — a send that
was transient and is no longer, or the reverse, changes what a caller
retries.

A release that fails half-way for a cause outside the code (a token, an
approval, the network) is finished by fixing that cause and running the
failed jobs again: a publication whose version crates.io already has says
so and succeeds. A failure that needs a change to the code needs a new
version. The release refuses a version that is not semver, one tagged
already, and a run on any branch but `main`. The tag is pushed on its own;
`main` is moved to it after, and refused when something was merged while
the release ran — the release is out all the same, and the tag is merged
into `main` by a pull request.

Nothing that compiles holds a credential. The `prepare` job packs and
verifies the tarball, the version set; the publishing job packs the same
tree again and publishes it without building it (`cargo publish
--no-verify`, in `scripts/publish-crate.sh`), so no build script or proc
macro runs next to a token. Every action is pinned to a commit
(`.github/dependabot.yml` proposes the new ones, and the lockfile's), CI's
`workflows` job runs [zizmor](https://docs.zizmor.sh) over the workflows,
and a scheduled workflow (`advisories.yml`) looks every day for an advisory
published against what the lockfile holds.

## Once, before the first release

- In the repository's settings, **Environments → New environment**
  `release`, with the maintainers who approve a release as its required
  reviewers.
- A crate's first version has no one to trust yet — crates.io attaches a
  Trusted Publisher only to a crate that exists — so 0.1.0 is published with
  a token, as the `release` environment's secret `CARGO_REGISTRY_TOKEN`: a
  crates.io token (Account Settings → API Tokens) with the scopes
  `publish-new` and `publish-update`.

## Once, after the first release

Make the workflow the only publisher, and delete the token: on crates.io,
the crate's **Settings → Trusted Publishing → Add**: owner `rsansores`,
repository `magic_channels`, workflow `release.yml`, environment `release`.
Then delete the secret from the `release` environment and revoke the token.
The workflow still names `CARGO_REGISTRY_TOKEN` as a fallback, for a crate
whose trust is lost; set it only for as long as it takes to publish, and
revoke it after.

docs.rs builds the crate with every feature (`[package.metadata.docs.rs]`).
