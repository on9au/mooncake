{
  description = "mooncake: a statically typed language that compiles to Roblox Luau";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = {
    self,
    nixpkgs,
    ...
  }: let
    lib = nixpkgs.lib;
    forEachSystem = f:
      lib.genAttrs ["aarch64-darwin" "aarch64-linux" "x86_64-linux"]
      (system: f nixpkgs.legacyPackages.${system});

    version = (lib.importTOML ./Cargo.toml).workspace.package.version;

    # What the Rust build reads: manifests, sources, the built-in bindings and the
    # editor files a test compares with what the compiler generates.
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
        ./clippy.toml
        ./.cargo
        ./crates
        ./xtask
        ./bindings
        ./tests
        ./editors
      ];
    };

    # Keep the tag in sync with pkgs.luau-lsp.version.
    robloxDefs = pkgs:
      pkgs.fetchurl {
        url = "https://raw.githubusercontent.com/JohnnyMorganz/luau-lsp/1.69.0/scripts/globalTypes.None.d.luau";
        hash = "sha256-EsyWLoOHxrZuV7NWz+yuaglX5cwUN24LF6Zh3fFJPB0=";
      };

    # The compiler and the language server, built from one workspace.
    mkMooncake = pkgs:
      pkgs.rustPlatform.buildRustPackage {
        pname = "mooncake";
        inherit version src;
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = ["--package" "mooncake_cli" "--package" "mooncake_lsp"];
        # The checks run the tests.
        doCheck = false;
        meta = {
          description = "Compiler and language server for mooncake, a language that compiles to Roblox Luau";
          mainProgram = "mooncake";
          platforms = lib.platforms.unix;
        };
      };

    # The Neovim plugin: filetype, syntax fallback and `vim.lsp.enable('mooncake')`.
    mkMooncakeNvim = pkgs:
      pkgs.vimUtils.buildVimPlugin {
        pname = "mooncake-nvim";
        inherit version;
        src = ./editors/neovim;
      };

    # A check that runs one cargo command over the workspace, offline.
    cargoCheck = pkgs: name: command:
      pkgs.stdenv.mkDerivation {
        name = "mooncake-${name}";
        inherit src;
        cargoDeps = pkgs.rustPlatform.importCargoLock {lockFile = ./Cargo.lock;};
        nativeBuildInputs = with pkgs; [
          cargo
          clippy
          rustc
          rustfmt
          rustPlatform.cargoSetupHook
          luau
          luau-lsp
        ];
        MOONCAKE_ROBLOX_DEFS = robloxDefs pkgs;
        buildPhase = ''
          runHook preBuild
          ${command}
          runHook postBuild
        '';
        installPhase = "touch $out";
      };
  in {
    packages = forEachSystem (pkgs: rec {
      mooncake = mkMooncake pkgs;
      mooncake-nvim = mkMooncakeNvim pkgs;
      default = mooncake;
    });

    apps = forEachSystem (pkgs: let
      package = self.packages.${pkgs.stdenv.hostPlatform.system}.mooncake;
    in rec {
      mooncake = {
        type = "app";
        program = "${package}/bin/mooncake";
        meta.description = "The mooncake compiler";
      };
      mooncake-lsp = {
        type = "app";
        program = "${package}/bin/mooncake-lsp";
        meta.description = "The mooncake language server";
      };
      default = mooncake;
    });

    checks = forEachSystem (pkgs: {
      fmt = cargoCheck pkgs "fmt" "cargo fmt --all --check";
      clippy = cargoCheck pkgs "clippy" "cargo clippy --offline --all-targets -- -D warnings";
      tests = cargoCheck pkgs "tests" "cargo test --offline";
    });

    overlays.default = final: prev: {
      mooncake = mkMooncake final;
      vimPlugins = prev.vimPlugins // {mooncake-nvim = mkMooncakeNvim final;};
    };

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

        MOONCAKE_ROBLOX_DEFS = robloxDefs pkgs;

        MOONCAKE_API_DUMP = pkgs.fetchurl {
          url = "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/edfe9f220d0f0d629a193185119a11b10f4e3915/API-Dump.json";
          hash = "sha256-toi5iUv6gUKc1IAFrjACGOTUTL5/eOrhmArAZDxQDXw=";
        };
      };
    });

    formatter = forEachSystem (pkgs: pkgs.alejandra);
  };
}
