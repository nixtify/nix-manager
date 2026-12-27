# What the lists of programs such as `programs.nix` have to do with NixOS. They are modules of their own and need none of
# this. With it, a program can come from another release, and the running system says which lists it was built from.
self:
{
  config,
  lib,
  options,
  pkgs,
  ...
}:
let
  cfg = config.programs.nix-manager;

  # A list has this line at its top.
  mark = "# nix-manager: programs";

  # The place in the configuration, without the part that changes with every edit.
  shown =
    file:
    let
      inside = builtins.match "/nix/store/[^/]+/(.*)" file;
    in
    if inside == null then file else lib.head inside;

  # Every file that puts packages into the system, but not the packages. So this never goes round in circles.
  files = lib.unique (
    map (one: toString one.file) options.environment.systemPackages.definitionsWithLocations
  );
  texts = lib.genAttrs (lib.filter (
    file: lib.hasSuffix ".nix" file && builtins.pathExists file
  ) files) (builtins.readFile);
  # Nix cannot search in a long text, and the line is at its start.
  isList = text: lib.elem mark (lib.splitString "\n" (builtins.substring 0 4096 text));
  lists = lib.filterAttrs (_: isList) texts;

  releases = lib.filterAttrs (_: source: source != null) cfg.releases;
  # A set of packages that was made elsewhere cannot be changed, and NixOS refuses to try.
  canAdd = !options.nixpkgs.pkgs.isDefined;

  is =
    value:
    let
      answer = builtins.tryEval value;
    in
    answer.success && answer.value == true;
in
{
  options.programs.nix-manager = {
    releases = {
      stable = lib.mkOption {
        type = lib.types.nullOr lib.types.path;
        default = self.inputs.nixpkgs-stable.outPath;
        defaultText = lib.literalMD "the stable release that Nix Manager knows";
        description = "Where `stable.` in front of a package leads to. With `null`, there is no such thing.";
      };
      unstable = lib.mkOption {
        type = lib.types.nullOr lib.types.path;
        default = null;
        example = lib.literalExpression "inputs.nixpkgs-unstable";
        description = "Where `unstable.` in front of a package leads to, for a system on a stable release.";
      };
    };
    packageLists = lib.mkOption {
      type = lib.types.listOf lib.types.path;
      default = [ ];
      visible = false;
      description = "Lists as TOML files, which are gone.";
    };
  };

  config = lib.mkMerge [
    {
      # An empty one is no reason to stop anybody.
      assertions = map (file: {
        assertion = lib.importTOML file == { };
        message = ''
          Programs are not read from ${shown (toString file)} any more. Write them into a list in Nix, as the README of
          Nix Manager shows, and remove programs.nix-manager.packageLists.
        '';
      }) cfg.packageLists;
    }
    (lib.mkIf cfg.enable {
      nixpkgs.overlays = lib.mkIf canAdd [
        (
          final: prev:
          lib.mapAttrs (
            name: source:
            # Somebody can have a set with this name already.
            prev.${name} or (import source {
              inherit (final.stdenv.hostPlatform) system;
              inherit (final) config;
            })
          ) releases
        )
      ];

      environment.etc."nix-manager/programs.json".text = builtins.toJSON {
        lists = lib.mapAttrs' (file: lib.nameValuePair (shown file)) lists;
        releases = lib.filter (name: pkgs ? ${name}) [
          "stable"
          "unstable"
        ];
        allowsUnfree = is (pkgs.config.allowUnfree or false);
      };
    })
  ];
}
