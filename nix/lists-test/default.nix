# Proves that nothing in a list stops a system. The packages are made here, so that the answers are the same with every
# version of Nixpkgs.
{ self, pkgs }:
let
  inherit (pkgs) lib;

  overlay =
    final: _:
    let
      make =
        name: meta: final.runCommand name { inherit meta; } "mkdir -p $out/bin; touch $out/bin/${name}";
      good = lib.genAttrs [ "above-all" "own" "off" "plain" "switched-off" "switched-on" ] (
        name: make name { }
      );
    in
    good
    // {
      agreed = make "agreed" { license = lib.licenses.unfree; };
      unpaid = make "unpaid" { license = lib.licenses.unfree; };
      aborted = make "aborted" { } // {
        outPath = throw "This has another reason";
      };
      broken = make "broken" { broken = true; };
      foreign = make "foreign" { platforms = [ ]; };
      function = _: make "function" { };
      removed = throw "This has another name now";
      set = lib.genAttrs [ "quoted" "dotted" ] (name: make name { });
      text = "plain";
      unsafe = make "unsafe" { knownVulnerabilities = [ "Everybody can come in" ]; };
    };

  configure =
    module:
    (self.inputs.nixpkgs.lib.nixosSystem {
      modules = [
        self.nixosModules.default
        module
        {
          boot.isContainer = true;
          system.stateVersion = lib.trivial.release;
          programs.nix-manager.packageLists = [
            ./shared.toml
            ./computer.toml
          ];
        }
      ];
    }).config;

  computer = configure {
    nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
    nixpkgs.overlays = [ overlay ];
  };
  # Nobody can change what is allowed in a set of packages that was made elsewhere.
  foreign = configure { nixpkgs.pkgs = pkgs.extend overlay; };

  read = config: builtins.fromJSON config.environment.etc."nix-manager/packages.json".text;
  problems =
    config:
    lib.mapAttrs (_: one: one.problem) (
      lib.filterAttrs (_: one: one.problem != null) (read config).packages
    );

  expected = {
    "" = "is not in Nixpkgs";
    "\"; \${builtins.abort \"no\"}\n'' + ''" = "is not in Nixpkgs";
    "../../etc/passwd" = "is not in Nixpkgs";
    aborted = "does not work in this version of Nixpkgs";
    broken = "is marked as broken";
    "deeper.plain" = "is not in Nixpkgs";
    foreign = "does not work on this kind of computer";
    function = "is not a package";
    list = "is neither true nor false";
    number = "is neither true nor false";
    odd = "is neither true nor false";
    unpaid = "is not free software, and the configuration does not allow it";
    removed = "was removed from Nixpkgs or has another name now";
    set = "is not a package";
    "set..quoted" = "is not in Nixpkgs";
    text = "is not a package";
    unknown = "is not in Nixpkgs";
    unsafe = "has known security holes";
  };

  failures = lib.runTests {
    testProblems = {
      expr = problems computer;
      inherit expected;
    };
    testWarnings = {
      expr = lib.length computer.warnings;
      expected = lib.length (lib.attrNames expected);
    };
    testOtherPackages = {
      expr = problems foreign;
      expected = expected // {
        agreed = expected.unpaid;
      };
    };
    testLists = {
      expr = (read computer).lists;
      expected = [
        "nix/lists-test/shared.toml"
        "nix/lists-test/computer.toml"
      ];
    };
    testLastWord = {
      expr = (read computer).packages.switched-off;
      expected = {
        category = "Games";
        file = "nix/lists-test/computer.toml";
        on = false;
        problem = null;
      };
    };
  };
in
if failures != [ ] then
  throw "The lists of packages do not work as they should: ${lib.generators.toPretty { } failures}"
else
  pkgs.runCommand "package-lists"
    {
      path = computer.system.path;
      # Only worked out and not built, which is where a bad name would end everything.
      systems = map (config: builtins.unsafeDiscardStringContext config.system.build.toplevel.drvPath) [
        computer
        foreign
      ];
    }
    ''
      for name in above-all agreed dotted own plain quoted switched-on; do
        test -e $path/bin/$name
      done
      for name in broken off unpaid switched-off unsafe; do
        test ! -e $path/bin/$name
      done
      touch $out
    ''
