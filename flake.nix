{
  description = "Graphical manager for NixOS systems that are built from a flake";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # Only for programs that somebody wants from there. Nothing is downloaded without one.
    nixpkgs-stable.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";
  };

  outputs =
    { self, nixpkgs, ... }:
    let
      inherit (nixpkgs) lib;
      eachSystem =
        build:
        lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system: build nixpkgs.legacyPackages.${system});
      # A small one that has the program, with its window or without.
      computer =
        pkgs: window:
        lib.nixosSystem {
          modules = [
            self.nixosModules.default
            {
              nixpkgs.pkgs = pkgs;
              boot.isContainer = true;
              system.stateVersion = lib.trivial.release;
              programs.nix-manager = {
                enable = true;
                inherit window;
              };
            }
          ];
        };
    in
    {
      packages = eachSystem (pkgs: rec {
        nix-manager = pkgs.callPackage ./nix/package.nix { };
        # Only what runs in a terminal, for a computer without a desktop.
        nix-manager-tui = nix-manager.override { withWindow = false; };
        default = nix-manager;
      });

      overlays.default = final: _: {
        nix-manager = final.callPackage ./nix/package.nix { };
      };

      nixosModules.default = import ./nix/nixos.nix self;
      homeModules.default = import ./nix/home-manager.nix self;

      checks = eachSystem (pkgs: {
        package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
        terminal = self.packages.${pkgs.stdenv.hostPlatform.system}.nix-manager-tui;
        nixos = (computer pkgs true).config.system.path;
        nixos-terminal = (computer pkgs false).config.system.path;
        lists = import ./nix/lists-test { inherit self pkgs; };
      });

      # Needs a computer that can run virtual machines, so it is not part of the checks.
      legacyPackages = eachSystem (pkgs: {
        vm-test = import ./nix/test.nix { inherit self pkgs; };
      });

      devShells = eachSystem (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            clippy
            rustfmt
            rust-analyzer
          ];
        };
      });

      formatter = eachSystem (pkgs: pkgs.nixfmt-tree);
    };
}
