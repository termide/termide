#!/usr/bin/env bash
#
# The Rust toolchain the project builds with, pinned in rust-toolchain.toml
# (which the workflows read through .github/actions/rust-toolchain) and
# repeated in the tools' Docker images.
#
#     tools/release/rust-toolchain.sh            # the pin against the latest
#                                                # stable; exits 1 when behind
#     tools/release/rust-toolchain.sh bump       # pin the latest stable
#     tools/release/rust-toolchain.sh bump 1.100.0
#
# The bump rewrites every copy of the pin, updates the flake's rust-overlay,
# which must know the version, then checks the copies with
# tools/release/version.sh --check. It leaves the MSRV (rust-version in
# Cargo.toml) alone: packagers build with their own rustc, and clippy keeps
# the code within it. What the new clippy objects to is the caller's to fix:
# `cargo clippy --workspace --all-targets --fix --allow-dirty`, then by hand.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

STABLE_MANIFEST=https://static.rust-lang.org/dist/channel-rust-stable.toml

pinned() { sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml; }

latest() {
    local manifest
    manifest="$(curl -fsSL "$STABLE_MANIFEST")"
    awk '/^\[pkg\.rust\]/ { found = 1; next }
         found && /^version = "/ { sub(/^version = "/, ""); sub(/ .*/, ""); print; exit }' \
        <<<"$manifest"
}

status() {
    local pin stable
    pin="$(pinned)"
    stable="$(latest)"
    [ -n "$stable" ] || { printf 'rust-toolchain: no stable version in %s\n' "$STABLE_MANIFEST" >&2; exit 2; }
    if [ "$pin" = "$stable" ]; then
        printf 'rust-toolchain: %s, the latest stable\n' "$pin"
    else
        printf 'rust-toolchain: %s pinned, %s is the latest stable\n' "$pin" "$stable"
        return 1
    fi
}

bump() {
    local new="${1:-}" old escaped
    [ -n "$new" ] || new="$(latest)"
    if ! printf '%s' "$new" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
        printf 'rust-toolchain: %s is not MAJOR.MINOR.PATCH\n' "$new" >&2
        exit 1
    fi
    old="$(pinned)"
    [ "$new" != "$old" ] || { printf 'rust-toolchain: already %s\n' "$new" >&2; exit 1; }
    escaped="$(printf '%s' "$old" | sed 's/\./\\./g')"
    perl -pi -e "s/^channel = \"$escaped\"/channel = \"$new\"/" rust-toolchain.toml
    perl -pi -e "s/rust:$escaped-/rust:$new-/" tools/screenshots/Dockerfile
    perl -pi -e "s/\b$escaped\b/$new/g" tools/bench/build.sh
    if command -v nix >/dev/null 2>&1; then
        nix --extra-experimental-features 'nix-command flakes' flake update rust-overlay
    else
        printf 'rust-toolchain: nix is not installed; run `nix flake update rust-overlay`, or the flake will not find %s\n' "$new" >&2
    fi
    printf 'rust-toolchain: %s -> %s\n' "$old" "$new"
    tools/release/version.sh --check
}

case "${1:-}" in
    "") status ;;
    bump) bump "${2:-}" ;;
    -h | --help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//' ;;
    *) printf 'rust-toolchain: unknown command %s\n' "$1" >&2; exit 1 ;;
esac
