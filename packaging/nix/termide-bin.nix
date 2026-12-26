# The binary published with the latest GitHub release, for installing without
# compiling. release.json names that release: its checksums exist only once it
# is out, so the release workflow writes them to main afterwards, and the
# version there may trail Cargo.toml's.
{ lib, stdenvNoCC, fetchurl, installShellFiles }:

let
  release = lib.importJSON ./release.json;
  system = stdenvNoCC.hostPlatform.system;
  asset = release.assets.${system} or (throw "termide-bin: no release binary for ${system}");
in
stdenvNoCC.mkDerivation {
  pname = "termide-bin";
  inherit (release) version;

  src = fetchurl {
    url = "https://github.com/termide/termide/releases/download/${release.version}/termide-${release.version}-${asset.target}.tar.gz";
    inherit (asset) sha256;
  };
  # The archive has no top-level directory.
  sourceRoot = ".";

  nativeBuildInputs = [ installShellFiles ];

  dontConfigure = true;
  dontBuild = true;
  # Already stripped; touching a macOS binary would break its signature.
  dontStrip = true;

  installPhase = ''
    runHook preInstall
    install -Dm755 termide $out/bin/termide
    install -Dm644 LICENSE $out/share/licenses/termide/LICENSE
    installShellCompletion --cmd termide \
      --bash completions/termide.bash \
      --zsh completions/_termide \
      --fish completions/termide.fish
    runHook postInstall
  '';

  meta = {
    description = "All-in-one terminal workspace: editor, file manager, terminal, git and coding agent (release binary)";
    homepage = "https://github.com/termide/termide";
    license = lib.licenses.mit;
    mainProgram = "termide";
    platforms = lib.attrNames release.assets;
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
  };
}
