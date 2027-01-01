{
  description = "ChronoVM — bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandboxes & pure-Rust CLI/transport for AI agent swarms";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
        "x86_64-darwin"
      ];
      forAllSystems = f:
        nixpkgs.lib.genAttrs systems (system:
          f (import nixpkgs { inherit system; })
        );
    in
    {
      packages = forAllSystems (pkgs:
        let
          chronovm-rig-exec = pkgs.rustPlatform.buildRustPackage {
            pname = "chronovm-rig-exec";
            version = "0.1.0";
            src = ./packages/rig-remote-chronovm;
            cargoLock.lockFile = ./packages/rig-remote-chronovm/Cargo.lock;

            meta = with pkgs.lib; {
              description = "Pure-Rust ChronoVM bare-metal KVM microVM CLI and Rig [remote.hosts] transport";
              homepage = "https://chronovm.com";
              license = licenses.mit;
              mainProgram = "chronovm-rig-exec";
            };
          };
        in
        {
          inherit chronovm-rig-exec;
          default = chronovm-rig-exec;
        }
      );

      apps = forAllSystems (pkgs: {
        default = {
          type = "app";
          program = "${self.packages.${pkgs.stdenv.hostPlatform.system}.chronovm-rig-exec}/bin/chronovm-rig-exec";
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            rustc
            cargo
            clippy
            rustfmt
            python312
            nodejs_22
          ];
        };
      });
    };
}
