# Termide Packaging

This directory contains packaging configurations for various Linux, macOS and Windows package managers.

## Debian/Ubuntu (.deb)

Configuration is in the main `Cargo.toml` under `[package.metadata.deb]`.

**Build package:**
```bash
cargo install cargo-deb
cargo deb
```

Output: `target/debian/termide_<version>-1_<arch>.deb`

## Fedora/RHEL (.rpm)

Configuration is in the main `Cargo.toml` under `[package.metadata.generate-rpm]`.

**Build package:**
```bash
cargo install cargo-generate-rpm
cargo build --release
cargo generate-rpm
```

Output: `target/generate-rpm/termide-<version>-1.<arch>.rpm`

## Arch Linux (AUR)

Two packages are available on [AUR](https://aur.archlinux.org/):
- `termide` - Builds from source
- `termide-bin` - Uses pre-built binaries from GitHub releases

**Installation (using yay or paru):**
```bash
yay -S termide      # or termide-bin
```

**Local testing:**
```bash
cd aur
makepkg -si                     # source package
makepkg -p PKGBUILD-bin -si     # binary package
```

> **Note:** AUR packages are automatically updated via GitHub Actions when a new release is tagged.

## Homebrew (macOS/Linux)

Formula is maintained in a separate tap repository: [termide/homebrew-termide](https://github.com/termide/homebrew-termide)

**Installation:**
```bash
brew tap termide/termide
brew install termide
```

> **Note:** Homebrew formula is automatically updated via GitHub Actions when a new release is tagged.

## WinGet (Windows)

The package is `Termide.Termide` in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs): a portable install of `termide.exe` from the release's `.zip`.

The release workflow opens a pull request there for each new version, once this is set up (the first version was submitted by hand):
1. An account forks `winget-pkgs`; its classic token with the `public_repo` and `workflow` scopes becomes the `WINGET_TOKEN` secret. The token can write to every public repository of its account, so prefer an account without access to this one.
2. The repository variable `WINGET_FORK_USER` names that account. Until it is set, the job is skipped.

The job is `.github/workflows/winget.yml`. To try the token, or to submit a release that was missed, run it by hand: `gh workflow run winget.yml -f version=X.Y.Z` builds the manifest without opening a pull request, and `-f dry_run=false` opens it. It runs [Komac](https://github.com/russellbanks/Komac) pinned by version and checksum, since Komac is given the token; update both together.

## GitHub Actions

Automated packaging is configured in `.github/workflows/release.yml`.

On each tag push, the workflow automatically:
1. Runs quality checks (fmt, clippy, tests, cargo-deny)
2. Builds binaries: Linux x64/arm64 (glibc and musl), macOS x64/arm64, Windows x64
3. Creates .deb and .rpm packages (x86_64)
4. Uploads all artifacts to GitHub Releases
5. Updates AUR packages (termide and termide-bin)
6. Updates the Homebrew tap formula
7. Points the Nix package `termide-bin` at the release, on `main`
8. Opens a pull request to `winget-pkgs`, when `WINGET_FORK_USER` is set
9. Updates the website

**Required secrets for automation:**
- `AUR_SSH_KEY` - Private SSH key for pushing to AUR
- `HOMEBREW_TAP_SSH_KEY` - Deploy key with write access to the homebrew-termide repo
- `WINGET_TOKEN` - Token of the account that holds the `winget-pkgs` fork
- `SITE_DEPLOY_KEY` - Deploy key with write access to the website repository

## NixOS

The project includes a `flake.nix` in the root directory for Nix users.

**Build with Nix:**
```bash
nix build
```

**Run the release binary without compiling:**
```bash
nix run github:termide/termide#termide-bin
```

`termide-bin` (`packaging/nix/`) takes the version and checksums from
`release.json`. The release workflow updates it on `main` once a release is
out; after replacing a release's archives by hand, run
`tools/release/nix-release.sh <version>` and commit the result.

## Notes

- `tools/release/version.sh <version>` bumps the version everywhere it is repeated, the in-repo PKGBUILDs and `flake.nix` among them; CI runs `tools/release/version.sh --check`
- The release workflow fills in the checksums of the AUR packages and the Homebrew formula
- For official repository inclusion (Debian, Fedora, Homebrew Core), additional review processes apply
