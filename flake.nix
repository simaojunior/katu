{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.11-small";
    rust-overlay.url = "github:oxalica/rust-overlay";
  };

  outputs = {
    self,
    nixpkgs,
    rust-overlay,
    ...
  }: let
    inherit (nixpkgs.lib) genAttrs;
    inherit (nixpkgs.lib.systems) flakeExposed;
    forAllSystems = f:
      genAttrs flakeExposed (system:
        f (import nixpkgs {
          inherit system;
          overlays = [rust-overlay.overlays.default];
        }));
  in {
    packages = forAllSystems (pkgs: {
      default = pkgs.rustPlatform.buildRustPackage {
        pname = "katu";
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
        src = self;
        cargoLock.lockFile = ./Cargo.lock;

        # cargo-nextest isn't wired up for a sandboxed build (no /proc pid
        # ancestry, no real pty), so run the plain `cargo test` unit suite.
        doCheck = true;

        meta = {
          description = "A minimalist terminal multiplexer with first-class AI context";
          homepage = "https://github.com/simaojunior/katu";
          license = pkgs.lib.licenses.mit;
          mainProgram = "katu";
        };
      };
    });

    devShells = forAllSystems (pkgs: let
      inherit (pkgs) mkShell;
      # Pinned by rust-toolchain.toml so the devshell and CI share one
      # rustfmt/clippy, keeping `cargo fmt --all --check` deterministic.
      rust-toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
    in {
      default = mkShell {
        name = "katu";
        packages = with pkgs; [
          rust-toolchain
          cargo-watch
          cargo-nextest
          lefthook
          nodejs_24
          bun
        ];

        # Wire up the git hooks (branch guards + CI mirror) for anyone who
        # enters the devshell. Idempotent and quiet; never blocks shell entry.
        shellHook = ''
          lefthook install > /dev/null 2>&1 || true
        '';
      };
    });
  };
}
