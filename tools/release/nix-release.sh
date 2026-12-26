#!/usr/bin/env bash
#
# Points the Nix package termide-bin at a published release.
#
#     tools/release/nix-release.sh 0.50.0
#
# Writes packaging/nix/release.json from the .sha256 files published beside
# the release's archives. The release workflow runs it once the release is out.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

VERSION="${1:-}"
if ! printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
    sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//' >&2
    exit 1
fi

# Nix system and release target. Linux takes the static musl build: the gnu
# one needs a loader path that NixOS does not have.
SYSTEMS=(
    "aarch64-darwin:aarch64-apple-darwin"
    "aarch64-linux:aarch64-unknown-linux-musl"
    "x86_64-darwin:x86_64-apple-darwin"
    "x86_64-linux:x86_64-unknown-linux-musl"
)

assets=""
for entry in "${SYSTEMS[@]}"; do
    system="${entry%%:*}" target="${entry##*:}"
    url="https://github.com/termide/termide/releases/download/$VERSION/termide-$VERSION-$target.tar.gz.sha256"
    sha256=$(curl -fsSL --retry 3 "$url")
    if ! printf '%s' "$sha256" | grep -Eq '^[0-9a-f]{64}$'; then
        printf 'nix-release: %s is not a SHA-256\n' "$url" >&2
        exit 1
    fi
    assets+="${assets:+,$'\n'}    \"$system\": { \"target\": \"$target\", \"sha256\": \"$sha256\" }"
done

printf '{\n  "version": "%s",\n  "assets": {\n%s\n  }\n}\n' "$VERSION" "$assets" \
    > packaging/nix/release.json
printf 'nix-release: termide-bin is %s\n' "$VERSION"
