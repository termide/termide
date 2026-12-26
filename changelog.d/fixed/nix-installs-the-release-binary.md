- **Nix installs termide again, and without compiling it.** `nix run` and
  `nix profile install` stopped with `attribute '"1.100.1"' missing`, as the
  flake's Rust overlay was older than the compiler it asked for. The new
  package `github:termide/termide#termide-bin` takes the release binary, and
  the install script uses it for the latest version. Building from source no
  longer compiles and runs the tests.
