# Lists of programs in a real system. The packages are made here, so that the answers are the same with every version of
# Nixpkgs.
{ self, pkgs }:
let
  inherit (pkgs) lib;

  make =
    set: name: meta:
    set.runCommand name { inherit meta; } "mkdir -p $out/bin; touch $out/bin/${name}";
  overlay = final: _: {
    plain = make final "plain" { };
    left-out = make final "left-out" { };
    agreed = make final "agreed" { license = lib.licenses.unfree; };
    # Somebody who has such a set already keeps it.
    unstable.newer = make final "newer" { };
  };
  # Stands for another release of Nixpkgs.
  release = builtins.toFile "release.nix" ''
    { system, config }:
    { older = derivation { name = "older"; inherit system; builder = "/bin/sh"; args = [ "-c" "echo > $out" ]; }; }
  '';

  configure =
    modules:
    (self.inputs.nixpkgs.lib.nixosSystem {
      modules = modules ++ [
        self.nixosModules.default
        {
          boot.isContainer = true;
          system.stateVersion = lib.trivial.release;
          programs.nix-manager.enable = true;
        }
      ];
    }).config;

  computer = configure [
    ./programs.nix
    ./hosts/desk/programs.nix
    {
      nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
      nixpkgs.overlays = [ overlay ];
      programs.nix-manager.releases = {
        stable = release;
        unstable = release;
      };
      # Neither a list, nor something that this has to do with.
      environment.systemPackages = [ pkgs.hello ];
    }
  ];
  # Nobody can add another release to a set of packages that was made elsewhere.
  foreign = configure [
    ./hosts/desk/programs.nix
    {
      nixpkgs.pkgs = import self.inputs.nixpkgs {
        inherit (pkgs.stdenv.hostPlatform) system;
        config.allowUnfree = true;
        overlays = [ overlay ];
      };
    }
  ];
  outdated =
    file:
    lib.any (one: !one.assertion)
      (configure [
        {
          nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
          programs.nix-manager.packageLists = [ (builtins.toFile "packages.toml" file) ];
        }
      ]).assertions;

  read = config: builtins.fromJSON config.environment.etc."nix-manager/programs.json".text;
  names = config: map lib.getName config.environment.systemPackages;

  failures = lib.runTests {
    testLists = {
      expr = (read computer).lists;
      expected = {
        "nix/lists-test/programs.nix" = builtins.readFile ./programs.nix;
        "nix/lists-test/hosts/desk/programs.nix" = builtins.readFile ./hosts/desk/programs.nix;
      };
    };
    testReleases = {
      expr = map (config: removeAttrs (read config) [ "lists" ]) [
        computer
        foreign
      ];
      expected = [
        {
          releases = [
            "stable"
            "unstable"
          ];
          allowsUnfree = false;
        }
        {
          releases = [ "unstable" ];
          allowsUnfree = true;
        }
      ];
    };
    testPrograms = {
      expr = lib.genAttrs [
        "plain"
        "left-out"
        "older"
        "agreed"
        "gamemode"
      ] (name: lib.elem name (names computer));
      expected = {
        plain = true;
        left-out = false;
        older = true;
        agreed = true;
        gamemode = true;
      };
    };
    testOutdated = {
      expr = map outdated [
        "# Nothing"
        "[Media]\nmpv = true"
      ];
      expected = [
        false
        true
      ];
    };
  };
in
if failures != [ ] then
  throw "The lists of programs do not work as they should: ${lib.generators.toPretty { } failures}"
else
  pkgs.runCommand "lists" {
    # Only worked out and not built.
    systems = map (config: builtins.unsafeDiscardStringContext config.system.build.toplevel.drvPath) [
      computer
      foreign
    ];
  } "touch $out"
