#!/usr/bin/env bash
# Sets the version of a release in Cargo.toml, brings the lockfile along, and
# dates the changelog's unreleased entry. In the working tree only: the
# release commits it once crates.io took the release.
#
#   scripts/set-version.sh <version> <date>
set -euo pipefail
cd "$(dirname "$0")/.."

version=${1:?the version to release}
date=${2:?the date of the release, YYYY-MM-DD}

sed -i "/^\[package\]/,/^\[/s/^version = \".*\"$/version = \"$version\"/" Cargo.toml
cargo update --workspace

# The entry being released: one already dated for this version, or an
# unreleased one — `## Unreleased`, or `## <this version> — unreleased`,
# never another version's — which this dates.
escaped=${version//./\\.}
entry="^## \(Unreleased\|$escaped — unreleased\)$"
if ! grep -q "^## $escaped — [0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}$" CHANGELOG.md; then
  grep -q "$entry" CHANGELOG.md \
    || { echo "CHANGELOG.md has no \"## Unreleased\" or \"## $version — unreleased\" entry" >&2; exit 1; }
  sed -i "0,/$entry/s//## $version — $date/" CHANGELOG.md
fi

scripts/check-versions.sh "$version"
