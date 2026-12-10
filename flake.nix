{
  description = "Nami: a distro-independent package manager on top of the nixpkgs binary cache";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      lib = pkgs.lib;
      version = (lib.importTOML ./Cargo.toml).package.version;
    in {
      packages.${system} = rec {
        # The CLI: one fully static (musl) binary, as ./build.sh makes it.
        nami = pkgs.pkgsStatic.rustPlatform.buildRustPackage {
          pname = "nami";
          inherit version;
          # (nami alone: namiOS's part, ../namios beside this repo, is outside the
          # flake's source. ./build.sh, or cargo, builds it in: build.rs.)
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./build.rs ./src ./examples/packages ./examples/projects ./examples/services ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          doCheck = false; # some tests run bash and read glibc's libc: `cargo test --release`
          # The bundle runtimes ride at the end of nami (after strip, which would drop it).
          postFixup = ''
            $out/bin/nami attach-bundle-runtime $out/bin/nami $out/bin/nami-bundle-runtime $out/bin/nami-bundle-runtime-net
          '';
        };

        default = nami;
      };

      # Everything the index, site and upload scripts use, without Docker; on
      # ARM Linux too (the catalog's job there, the public repo's catalog.yml).
      devShells = lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: let pkgs = nixpkgs.legacyPackages.${system}; in {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo rustc clippy rustfmt pkg-config
            (python3.withPackages (p: [ p.pillow p.pyyaml ]))
            curl jq xz zstd gnutar coreutils
            nix-eval-jobs
            rclone  # packaging/deploy-r2.sh uploads with it
            imagemagick  # packaging/publish-icons.py: icons that came as other formats, made PNG
            brotli  # index/history.py reads releases' packages.json.br
          ];
        };
      });
    };
}
