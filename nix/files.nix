# What the lists of programs and the files with switches have in common.
lib: {
  # The place in the configuration, without the part that changes with every edit.
  shown =
    file:
    let
      inside = builtins.match "/nix/store/[^/]+/(.*)" file;
    in
    if inside == null then file else lib.head inside;

  # Whether this line is at the top of a text. Nix cannot search in a long one.
  hasMark = mark: text: lib.elem mark (lib.splitString "\n" (builtins.substring 0 4096 text));
}
