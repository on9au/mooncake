{
  description = "mooncake: a statically typed language that compiles to Roblox Luau";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = {nixpkgs, ...}: let
    forEachSystem = f:
      nixpkgs.lib.genAttrs ["aarch64-darwin" "aarch64-linux" "x86_64-linux"]
      (system: f nixpkgs.legacyPackages.${system});
  in {
    devShells = forEachSystem (pkgs: {
      default = pkgs.mkShell {
        packages = with pkgs; [
          cargo
          clippy
          rust-analyzer
          rustc
          rustfmt
          taplo
          cargo-insta
          luau
          luau-lsp
        ];

        # nixpkgs' rustc carries no rust-src component, so rust-analyzer has
        # nowhere to read std from, no goto-definition or completion into it.
        # The login shell already exports this, but for the *system* rustc, so a
        # project on a different nixpkgs would read std from the wrong version.
        RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";

        # Use the tracked hooks in .githooks (pre-commit runs `cargo fmt --check`).
        shellHook = ''
          if command -v git >/dev/null 2>&1 && git rev-parse --git-dir >/dev/null 2>&1; then
            git config core.hooksPath .githooks
          fi
        '';

        # Keep the tag in sync with pkgs.luau-lsp.version.
        MOONCAKE_ROBLOX_DEFS = pkgs.fetchurl {
          url = "https://raw.githubusercontent.com/JohnnyMorganz/luau-lsp/1.69.0/scripts/globalTypes.None.d.luau";
          hash = "sha256-EsyWLoOHxrZuV7NWz+yuaglX5cwUN24LF6Zh3fFJPB0=";
        };

        MOONCAKE_API_DUMP = pkgs.fetchurl {
          url = "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/edfe9f220d0f0d629a193185119a11b10f4e3915/API-Dump.json";
          hash = "sha256-toi5iUv6gUKc1IAFrjACGOTUTL5/eOrhmArAZDxQDXw=";
        };
      };
    });

    formatter = forEachSystem (pkgs: pkgs.alejandra);
  };
}
