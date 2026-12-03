#!/usr/bin/env bash
# The version is Cargo.toml's. Given a version (a release's, without its
# `v`), fails when that is not the version, or the changelog has no dated
# entry for it.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n '/^\[package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || { echo "no version in Cargo.toml's [package]" >&2; exit 1; }

wrong=0
if [ $# -gt 0 ]; then
  [ "$1" = "$version" ] || { echo "the release is $1, and Cargo.toml says $version" >&2; wrong=1; }
  grep -q "^## $version — [0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}$" CHANGELOG.md \
    || { echo "CHANGELOG.md has no entry \"## $version — <date>\"" >&2; wrong=1; }
fi

[ "$wrong" = 0 ] && echo "the version is $version"
exit "$wrong"
