#!/usr/bin/env bash
# Checks every link the repository's documents make into the repository
# itself — the README, the changelog, the guides, the rustdoc comments —
# against the tree, as GitHub serves it: a link to a file or an anchor that
# is not there fails. Links elsewhere are not followed, so the check does
# not depend on the network. Needs lychee.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD

repo=https://github.com/rsansores/magic_channels
lychee --offline --include-fragments --no-progress \
  --remap "^$repo/(blob|tree|edit|raw)/main/(.*)$ file://$root/\$2" \
  --remap "^https://raw\.githubusercontent\.com/rsansores/magic_channels/main/(.*)$ file://$root/\$1" \
  --remap "^$repo/?$ file://$root/" \
  --exclude '^https?://' \
  README.md CHANGELOG.md CONTRIBUTING.md RELEASING.md \
  'src/**/*.rs' 'examples/**/*.rs'
