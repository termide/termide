# Contributing to Termide

Thank you for your interest in contributing to Termide! We welcome contributions from everyone, no matter how small. Whether you're fixing a typo, adding a feature, or improving documentation, your help is appreciated.

This document provides guidelines for contributing to Termide. Please read through it before submitting your contribution.

## Code of Conduct

This project adheres to the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you are expected to uphold this code. Please report unacceptable behavior to the project maintainers.

## Ways to Contribute

There are many ways to contribute to Termide:

- 🐛 **Bug Reports** - Help us identify and fix issues
- 💡 **Feature Requests** - Suggest new features or improvements
- 📝 **Documentation** - Improve or translate documentation
- 🌍 **Translations** - Add support for new languages (we support 15 languages, see `crates/i18n/`)
- 🎨 **Themes** - Create and share new color themes
- 🔧 **Code Contributions** - Fix bugs or implement new features
- 📢 **Spread the Word** - Star the project, share it with others

## Getting Started

### Prerequisites

- **Rust** via [rustup](https://rustup.rs/) — the exact version is pinned in `rust-toolchain.toml` and installed automatically
- **Git** for version control
- A terminal emulator (ideally with true color support)

### Setup

Clone the repository:

```bash
git clone https://github.com/termide/termide.git
cd termide
```

Activate the repository's git hooks (one command, once per clone):

```bash
git config core.hooksPath .githooks
```

Choose your preferred build method:

**Option 1: Standard (Cargo)**
```bash
cargo build
cargo run
```

`rust-toolchain.toml` pins the compiler, so rustup installs and selects the
exact version CI uses on the first `cargo` command — no manual `rustup
override` needed.

The workspace is pure Rust end-to-end (rustls/russh rather than OpenSSL or
libssh2), and the tree-sitter grammars build with whatever C compiler the
platform already has. There are no system libraries to install on Linux,
macOS or Windows beyond a working toolchain — on macOS, the Xcode Command
Line Tools (`xcode-select --install`).

**Option 2: Reproducible (Nix)**
```bash
nix develop  # Enter development environment
cargo build
```

For detailed setup instructions, architecture overview, and development guidelines, see the [Developer Guide](doc/en/developer-guide.md).

## Development Workflow

### Building and Testing

```bash
# Build the project
cargo build

# Run the application
cargo run

# Run tests (the root crate is a package too, so plain `cargo test` covers
# only it; --workspace covers every crate)
cargo test --workspace

# Run specific test
cargo test --workspace test_name

# Run one crate's tests
cargo test -p termide-git

# Build for release
cargo build --release
```

### Pre-commit Hook

The repository ships a pre-commit hook that runs the same gates as CI before
each commit:

- ✅ Documentation headings (`tools/docs/headings.sh`) and the version in every
  file that repeats it (`tools/release/version.sh --check`), for a commit of
  documentation alone as well
- ✅ Code formatting check (`cargo fmt --check`)
- ✅ Unused dependency declarations (`cargo machete`, when installed)
- ✅ Compilation and Clippy lints (`cargo clippy --workspace --all-targets -- -D warnings`,
  which runs the compiler checks, so there is no separate `cargo check`)
- ✅ Test suite (`cargo nextest run --workspace`, or `cargo test --workspace`
  without nextest)

CI also runs `cargo deny check`, the doctests (`cargo test --workspace --doc`)
and a release-mode test of the grammars on Linux, which the hook leaves out as
too slow for a commit.

The hook lives at `.githooks/pre-commit` and is versioned with the code, so it
is present in every clone — but git only runs it once you point the repository
at that directory:

```bash
git config core.hooksPath .githooks
```

This is per-clone configuration, so repeat it on each machine and for each new
checkout. Bypass the hook for a single commit with `git commit --no-verify`.
Use it as a final safety net, not as a replacement for targeted validation while you work. Prefer narrow crate-level `cargo test -p`, `cargo check -p`, and `cargo clippy -p` runs on the code you changed, then let the hook enforce the full repository-wide pass before commit.

## Code Standards

### Formatting

We use `rustfmt` for consistent code formatting:

```bash
# Check formatting
cargo fmt --check

# Apply formatting
cargo fmt
```

All code must be formatted before committing. The pre-commit hook will enforce this.

### Linting

We use Clippy in **strict mode** to maintain code quality:

```bash
# Run clippy
cargo clippy --workspace --all-targets -- -D warnings
```

**Important:**
- All warnings must be fixed before submitting a PR
- Use `#[allow(...)]` attributes only when absolutely necessary and document why
- Your PR will be rejected by CI if there are any clippy warnings

### Testing

All new features and bug fixes must include tests:

```bash
# Run all tests
cargo test --workspace

# Run tests with output
cargo test --workspace -- --nocapture

# Run tests for a specific module
cargo test -p termide-git diff
```

**Test Requirements:**
- **Unit tests**: Add tests in the same file using `#[cfg(test)]` modules
- **Integration tests**: Use the `tests/` directory for integration tests
- **Bug fixes**: Include regression tests to prevent the issue from recurring
- **Doc tests**: Examples in rustdoc comments are automatically tested

### Documentation

- Public API functions must have rustdoc comments (`///`)
- Include examples in documentation when helpful
- Update user documentation in `doc/en/` and `doc/ru/` for user-facing changes
- Keep documentation clear, concise, and accurate

## Commit Message Guidelines

We follow the [Conventional Commits](https://www.conventionalcommits.org/) specification.

### Format

```
<type>(<scope>): <description>

[optional body]

[optional footer]
```

### Types

- `feat:` - A new feature
- `fix:` - A bug fix
- `docs:` - Documentation changes
- `chore:` - Routine tasks (CI, dependencies, etc.)
- `refactor:` - Code refactoring without functional changes
- `test:` - Adding or updating tests
- `perf:` - Performance improvements
- `style:` - Code style changes (formatting, whitespace)
- `revert:` - Reverting an earlier commit

The scope names the area changed (`fix(fm): …`, `feat(agent): …`); leave it
out when no single area fits.

### Rules

- Keep the first line short (about 50 characters, 72 at most)
- Use lowercase after the colon
- Use imperative mood ("add" not "added")
- No period at the end of the first line
- Wrap body at 72 characters if you add one

### Examples

```
feat: add Japanese language support

Implement i18n module for Japanese with all UI strings translated.
Includes proper pluralization rules and date formatting.

fix: resolve cursor position bug in multi-byte characters

The cursor was incorrectly positioned when editing lines containing
multi-byte UTF-8 characters (emoji, CJK, etc.). This fixes the issue
by using character indices instead of byte offsets.

Fixes: #123

docs: update installation guide for ARM64 Linux

Add instructions for installing on Raspberry Pi and ARM servers.
```

## Pull Request Process

### Before Submitting

1. **Ensure code quality:**
   ```bash
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

2. **Update documentation** if your changes affect user-facing behavior, and
   add a CHANGELOG entry for a user-visible change as a fragment under
   `changelog.d/<section>/` rather than editing `CHANGELOG.md` (see
   [changelog.d/README.md](changelog.d/README.md))

3. **Add tests** for new features or bug fixes

4. **Test manually** on different terminal sizes if you made UI changes

5. **Check cross-platform compatibility** if possible (Linux, macOS, WSL)

### Creating a Pull Request

1. **Fork** the repository
2. **Create a feature branch** from `main`:
   ```bash
   git checkout -b feat/amazing-feature
   ```
3. **Make your changes** with clear, descriptive commits
4. **Push** to your fork:
   ```bash
   git push origin feat/amazing-feature
   ```
5. **Open a Pull Request** with a clear description:
   - **What** changed and **why**
   - **How** to test the changes
   - Screenshots or GIFs for UI changes
   - Link to related issues (e.g., "Fixes #123")

### CI/CD Pipeline

All pull requests are automatically checked by our CI pipeline:

- ✅ **Formatting** - `cargo fmt --all -- --check`
- ✅ **Clippy** - `cargo clippy --workspace --all-targets -- -D warnings` (strict mode; it covers compilation)
- ✅ **Tests** - `cargo nextest run --workspace --profile ci` on Linux and macOS, the crates
  that deal with paths, programs and shells on Windows, plus
  `cargo test --release -p termide-highlight` on Linux (the grammars' C code optimised as released)
- ✅ **Doctests** - `cargo test --workspace --doc` (nextest does not run them)
- ✅ **Unused dependencies** - `cargo machete`
- ✅ **Version** - `tools/release/version.sh --check` (the release version agrees in every copy)
- ✅ **Translated docs** - `tools/docs/headings.sh` (`doc/ru/` keeps the headings of `doc/en/`)
- ✅ **Supply chain** - `cargo deny check`

Your PR must pass all checks before it can be merged.

## Code Review Expectations

### For Contributors

- Be open to feedback and suggestions
- Respond to review comments in a timely manner
- Small improvements (nits) are not blockers - incremental improvement is valued
- Ask questions if something is unclear

### For Reviewers

- Focus on helping contributors succeed
- Clearly distinguish between blocking issues and suggestions (nits)
- Check in this order:
  1. Does the change provide value?
  2. Are there any significant issues?
  3. Does it follow code standards?
  4. Are tests adequate?
  5. Is documentation updated (if needed)?
  6. Are commit messages clear?

## Reporting Issues

### Bug Reports

Use the [Bug Report template](.github/ISSUE_TEMPLATE/bug_report.md) when reporting bugs.

**Include:**
- Operating system and version (Linux/macOS/WSL)
- Termide version (`termide --version`)
- Terminal emulator and size
- Steps to reproduce
- Expected vs. actual behavior
- Screenshots or error messages
- Relevant logs if available

**Log locations:**

Each run writes its own `logs/YYYYMMDD-HHMMSS-mmm.log` (`mmm` being
milliseconds) into the directory of
the project you opened, `projects/<name>-<hash>/` under the data directory:

- Linux: `~/.local/share/termide/projects/<name>-<hash>/logs/`
  (or `$XDG_DATA_HOME/termide/projects/<name>-<hash>/logs/`)
- macOS: `~/Library/Application Support/termide/projects/<name>-<hash>/logs/`
- Windows: `%APPDATA%\termide\projects\<name>-<hash>\logs\`

`<name>` is the last component of the project's path and `<hash>` a hash of
the whole path.

`termide --diagnostics` prints the exact project directory for the current
project. Logs older than 24 hours are removed automatically. Setting
`logging.file_path` in `config.toml` overrides all of this with a single fixed
file.

### Feature Requests

Use the [Feature Request template](.github/ISSUE_TEMPLATE/feature_request.md) when suggesting new features.

**Describe:**
- The problem your feature would solve
- Your proposed solution
- Alternative solutions you've considered
- Potential drawbacks or challenges

## Communication

- **GitHub Issues** - For bug reports, feature requests, and technical discussions
- **GitHub Discussions** - For questions, ideas and general talk
- **Pull Requests** - For code review and implementation discussions
- **Telegram** - [@termide_news](https://t.me/termide_news) for news and release announcements, [@termide_talks](https://t.me/termide_talks) for chat

**Languages:** We welcome communication in both **English** and **Russian**.

## Internationalization (i18n)

Termide supports 15 languages: Bengali, Chinese, English, French, German, Hindi, Indonesian, Japanese, Korean, Portuguese, Russian, Spanish, Thai, Turkish, and Vietnamese.

### Adding a New Language

To add support for a new language:

1. Create a new TOML file in `crates/i18n/i18n/` (e.g., `ja.toml` for Japanese), using `en.toml` as a template (leave out its `[signatures]` table: only `en.toml` carries it, for the code generated from it)
2. Add the language to `SUPPORTED_LANGUAGES` in `crates/i18n/src/lib.rs`
3. Embed the file: add its code to the `match` in `load_language` in `crates/i18n/src/loader.rs`, and to the list in its `test_load_all_languages` test
4. Create documentation in `doc/<lang>/README.md` (optional but appreciated)
5. Test thoroughly, especially:
   - UI text rendering
   - Keyboard shortcuts (if your language uses different script)
   - Date/time formatting
   - Pluralization rules

### Translation Guidelines

- Maintain consistent terminology throughout the UI
- Keep translations concise - UI space is limited
- Use natural, idiomatic language
- Document any special pluralization rules in comments
- Test on actual terminals to ensure text fits properly

## Theme Contributions

Termide has a flexible theming system. You can create and contribute new themes.

### Creating a New Theme

1. Create `crates/theme/themes/your-theme-name.toml`, using an existing theme
   such as `dracula.toml` or `nord.toml` as a starting point, and register it
   in `crates/theme/src/lib.rs`: an `include_str!` constant, a `OnceLock`
   static and a `BuiltinThemeEntry` in `BUILTIN_THEMES`, alongside the others
2. Test your theme with different panels:
   - File Manager
   - Text Editor
   - Terminal
   - Agent
3. Ensure good contrast and readability
4. Test in both light and dark terminal backgrounds

### Theme Structure

The theme file format and its color keys are described in
[doc/en/themes.md](doc/en/themes.md#theme-file-structure).

### Submitting a Theme

1. (Optional) Render its preview with `tools/screenshots/run.sh themes`; the
   website repository's `sync-shots.sh` takes it into the theme gallery
2. Add it to the theme table in `doc/en/themes.md`, `doc/ru/themes.md` and
   `doc/zh/themes.md`, and update the theme count there and in `README.md`,
   `README.ru.md` and `README.zh.md`
3. Submit a pull request with the title: `feat: add [theme name] theme`

## File Locations

Termide follows the [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir-spec/basedir-spec-latest.html) for organizing application files:

### Configuration
**Linux/BSD:** `$XDG_CONFIG_HOME/termide/` (default: `~/.config/termide/`)
**macOS:** `~/Library/Application Support/termide/`
**Windows:** `%APPDATA%\termide\`

Contains:
- `config.toml` - Application configuration
- `themes/` - User-defined color themes

### Data
**Linux/BSD:** `$XDG_DATA_HOME/termide/` (default: `~/.local/share/termide/`)
**macOS:** `~/Library/Application Support/termide/`
**Windows:** `%APPDATA%\termide\`

Contains:
- `projects/` - Per-project saved layouts, unsaved buffers, and per-run logs

### Logs

Logs live in the project directory, not in a cache directory — see
[Log locations](#bug-reports) above. One file per run,
`projects/<name>-<hash>/logs/YYYYMMDD-HHMMSS-mmm.log`, pruned after 24 hours;
a log past 10 MB is set aside as `<name>.1` and begun afresh.

## Development Resources

- **Developer Guide**: [doc/en/developer-guide.md](doc/en/developer-guide.md) - Detailed technical documentation
- **Architecture**: [doc/en/architecture.md](doc/en/architecture.md) - System architecture overview
- **Code of Conduct**: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) - Community guidelines
- **Security Policy**: [SECURITY.md](SECURITY.md) - Security reporting and supported versions

## License

By contributing to Termide, you agree that your contributions will be licensed under the [MIT License](LICENSE). You keep the copyright to your contributions; there is no CLA or copyright assignment.

---

## Thank You! ❤️

Every contribution, no matter how small, makes Termide better. We appreciate your time and effort in helping improve this project.

If you have questions or need help, don't hesitate to ask in GitHub Issues or Discussions, or in the [@termide_talks](https://t.me/termide_talks) Telegram group. We're here to help!

Happy coding! 🚀
