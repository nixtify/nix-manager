# What NixOS knows about the files with switches: what each switch does, what else can be chosen, and how the files were
# when the system was built. They are modules of their own and need none of this.
{
  config,
  extendModules,
  lib,
  modulesPath,
  options,
  ...
}:
let
  inherit (import ./files.nix lib) hasMark shown;

  # The files that this system is made of, as NixOS itself counts them. Those of other computers are not among them, and
  # nothing is read that NixOS has not read already. A file that is locked, such as one with secrets, would stop a build.
  keys = lib.concatMap (
    module: lib.optionals (!module.disabled) ([ module.key ] ++ keys module.imports)
  );
  isOwn = key: lib.hasPrefix "/" key && !lib.hasPrefix (toString modulesPath + "/") key;
  # A folder stands for the file that Nix takes from it.
  toFile = key: if lib.hasSuffix ".nix" key then key else key + "/default.nix";
  files = lib.filter builtins.pathExists (
    map toFile (lib.unique (lib.filter isOwn (keys ((extendModules { }).graph or [ ]))))
  );
  texts = lib.filterAttrs (_: hasMark "# nix-manager: switches") (
    lib.genAttrs files builtins.readFile
  );

  # What a file sets, given to it what NixOS gives to every module.
  read =
    file:
    let
      module = import file;
      given = config._module.specialArgs or { } // {
        inherit config lib options;
      };
      wanted = lib.mapAttrs (name: _: given.${name} or config._module.args.${name}) (
        lib.functionArgs module
      );
      set = if lib.isFunction module then module (given // wanted) else module;
    in
    if set ? config || set ? options then set.config or { } else set;

  # Goes along with a set until there is an option for it. What is set there is never looked at, because nobody has to
  # need it. Conditions and the like are left out.
  walk =
    path: known: set:
    lib.concatMap (
      name:
      let
        here = path ++ [ name ];
        option = known.${name};
      in
      try (
        if lib.isOption option then
          [ (lib.nameValuePair (lib.showOption here) (about option)) ]
        else if isPlain option && isPlain set.${name} then
          walk here option set.${name}
        else
          [ ]
      )
    ) (lib.filter (name: known ? ${name}) (lib.attrNames set));
  isPlain = value: lib.isAttrs value && !(value ? _type);

  about = option: {
    description = lib.concatStrings (words [ (option.description.text or option.description or "") ]);
    choices = words (choices option.type);
  };
  words = list: map builtins.unsafeDiscardStringContext (lib.filter lib.isString list);
  # The names that an option takes, if it is one of a few or a list of these.
  choices =
    type:
    if type.name == "enum" then
      type.functor.payload.values
    else if
      lib.elem type.name [
        "listOf"
        "nullOr"
        "unique"
      ]
    then
      choices type.nestedTypes.elemType
    else
      [ ];

  # Nothing in here is worth a system that cannot be built.
  try =
    list:
    let
      answer = builtins.tryEval (builtins.deepSeq list list);
    in
    lib.optionals answer.success answer.value;
in
{
  config = lib.mkIf config.programs.nix-manager.enable {
    environment.etc."nix-manager/switches.json".text = builtins.toJSON {
      files = lib.mapAttrs' (
        file: text:
        lib.nameValuePair (shown file) {
          inherit text;
          options = lib.listToAttrs (walk [ ] options (read file));
        }
      ) texts;
    };
  };
}
