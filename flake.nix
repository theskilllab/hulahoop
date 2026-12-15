{
  description = "Hulahoop — the acceptance loop for coding agents";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "aarch64-linux" "x86_64-linux" "aarch64-darwin" ];
      forEach = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in {
      packages = forEach (pkgs: rec {
        hulahoop = pkgs.callPackage ./nix/package.nix { };
        default = hulahoop;
      });

      nixosModules.default = import ./nix/module.nix self;

      checks = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system:
        let pkgs = nixpkgs.legacyPackages.${system}; in {
          vm = import ./nix/vm-test.nix { inherit pkgs; module = self.nixosModules.default; };
        });

      devShells = forEach (pkgs:
        let
          linuxInputs = pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux (with pkgs; [
            webkitgtk_4_1
            gtk3
            libsoup_3
            glib
            cairo
            pango
            gdk-pixbuf
            librsvg
            at-spi2-atk
            openssl
            pkg-config
            xvfb-run
            mold
          ]);
          # Linux links with mold: the test programs link in a fraction of the
          # time and memory GNU ld takes. Cargo is given the linker, not a
          # rustc flag, so a RUSTFLAGS of the caller's cannot switch it off.
          # Only this shell does it: the packages above and a build outside
          # nix link as they did.
          moldLinker = pkgs.writeShellScriptBin "hulahoop-cc-mold" ''
            exec cc -fuse-ld=mold "$@"
          '';
          rustTarget = pkgs.stdenv.hostPlatform.rust.rustcTarget;
          linkerVariable = "CARGO_TARGET_${pkgs.lib.toUpper (builtins.replaceStrings [ "-" ] [ "_" ] rustTarget)}_LINKER";
          linuxLinker = pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            ${linkerVariable} = "${moldLinker}/bin/hulahoop-cc-mold";
          };
        in {
          default = pkgs.mkShell {
            name = "hulahoop";
            packages = (with pkgs; [
              cargo
              rustc
              rustfmt
              clippy
              cargo-nextest
              nodejs_22
              pnpm
              python3
              python3Packages.pytest
              just
              jujutsu
              direnv
              nix-direnv
              sqlite
              git
              jq
            ]);
            buildInputs = linuxInputs;
            env = {
              RUST_BACKTRACE = "1";
              HULAHOOP_DEV_SHELL = "1";
            } // linuxLinker;
            shellHook = ''
              echo "hulahoop dev shell: rust $(rustc --version | cut -d' ' -f2), node $(node --version), jj $(jj --version | head -1 | cut -d' ' -f2)"
            '';
          };
        });
    };
}
