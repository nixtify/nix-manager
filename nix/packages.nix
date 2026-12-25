# Installs what is written in lists such as `packages.toml`. A package that cannot be installed is left out with a
# warning, and never stops the rest of the system.
{
  config,
  lib,
  options,
  pkgs,
  ...
}:
let
  cfg = config.programs.nix-manager;

  # Names of packages that are allowed although they are not free. Everything else at the top is a category.
  allowance = "allow-unfree";

  # `"kdePackages.kate" = true` and `kdePackages.kate = true` are the same.
  flatten =
    path: value:
    if lib.isAttrs value then
      lib.concatLists (lib.mapAttrsToList (name: flatten (path ++ [ name ])) value)
    else
      [ (lib.nameValuePair (lib.concatStringsSep "." path) value) ];

  # The place in the configuration, without the part that changes with every edit.
  shown =
    file:
    let
      inside = builtins.match "/nix/store/[^/]+/(.*)" (toString file);
    in
    if inside == null then toString file else lib.head inside;

  lists = map (file: {
    name = shown file;
    content = lib.importTOML file;
  }) cfg.packageLists;

  entries =
    list:
    let
      entry =
        category: one:
        lib.nameValuePair one.name {
          inherit category;
          file = list.name;
          on = one.value;
        };
      # A package can also stand above all categories.
      from =
        category: value:
        if lib.isAttrs value then
          map (entry category) (flatten [ ] value)
        else
          [ (entry "" (lib.nameValuePair category value)) ];
    in
    lib.listToAttrs (
      lib.concatLists (lib.mapAttrsToList from (removeAttrs list.content [ allowance ]))
    );

  # A later list has the last word, so a computer can switch off what all of them share.
  wanted = lib.mergeAttrsList (map entries lists);

  allowed =
    let
      names = map (list: lib.listToAttrs (flatten [ ] (list.content.${allowance} or { }))) lists;
    in
    lib.attrNames (lib.filterAttrs (_: value: value == true) (lib.mergeAttrsList names));

  is =
    value:
    let
      answer = builtins.tryEval value;
    in
    answer.success && answer.value == true;

  judge =
    name: one:
    let
      found = builtins.tryEval (lib.attrByPath (lib.splitString "." name) null pkgs);
      package = found.value;
      meta = package.meta or { };
      problem =
        if one.on == false then
          null
        else if one.on != true then
          "is neither true nor false"
        else if !found.success then
          "was removed from Nixpkgs or has another name now"
        else if package == null then
          "is not in Nixpkgs"
        # Has to be asked before the path, because a missing path is an error that nothing can catch.
        else if !is (lib.isDerivation package) then
          "is not a package"
        else if is (package.outPath != "") then
          null
        else if is (meta.insecure or false) then
          "has known security holes"
        else if is (meta.broken or false) then
          "is marked as broken"
        else if is (meta.unsupported or false) then
          "does not work on this kind of computer"
        else if is (meta.unfree or false) then
          "is not free software, and the configuration does not allow it"
        else
          "does not work in this version of Nixpkgs";
    in
    one // { inherit package problem; };

  known = lib.mapAttrs judge wanted;
in
{
  options.programs.nix-manager.packageLists = lib.mkOption {
    type = lib.types.listOf lib.types.path;
    default = [ ];
    example = lib.literalExpression "[ ./packages.toml ]";
    description = ''
      Lists of packages for the system, as TOML files that Nix Manager can change. Each table is a category, and each
      line in it a package that is on (`true`) or off (`false`). If a package is in several lists, the last one counts.

      Packages that are not free need a line in the table `allow-unfree`, unless the configuration allows all of them.
      It holds the name of the package without its version, such as `obsidian = true`.

      A package that cannot be installed is left out with a warning.
    '';
  };

  config = lib.mkMerge [
    (lib.mkIf (cfg.packageLists != [ ]) {
      environment.systemPackages = lib.concatMap (
        one: lib.optional (one.on == true && one.problem == null) one.package
      ) (lib.attrValues known);

      # Only names from the files. Asking a package for its licence here would go round in circles. A set of packages
      # that was made elsewhere cannot be changed, and NixOS refuses to try.
      nixpkgs.config = lib.mkIf (allowed != [ ] && !options.nixpkgs.pkgs.isDefined) {
        allowUnfreePackages = allowed;
      };

      warnings = lib.mapAttrsToList (name: one: "${one.file}: ${name} ${one.problem}. It was left out.") (
        lib.filterAttrs (_: one: one.problem != null) known
      );
    })
    # What the running system knows, for the window. Without lists it still says that this module is there.
    (lib.mkIf (cfg.enable || cfg.packageLists != [ ]) {
      environment.etc."nix-manager/packages.json".text = builtins.toJSON {
        version = 1;
        lists = map (list: list.name) lists;
        packages = lib.mapAttrs (_: one: {
          inherit (one)
            category
            file
            on
            problem
            ;
        }) known;
        allowsUnfree = is (pkgs.config.allowUnfree or false);
      };
    })
  ];
}
