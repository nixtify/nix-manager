# Options of a configuration, made by the person who uses it.
{ lib, ... }:
let
  inherit (lib) mkEnableOption mkOption types;
in
{
  options.my = {
    kernel = mkOption {
      type = types.nullOr (
        types.enum [
          "latest"
          "lts"
        ]
      );
    };
    desktops = mkOption {
      type = types.listOf (
        types.enum [
          "niri"
          "sway"
        ]
      );
      description = lib.mdDoc or lib.id "What the login screen offers.";
    };
    games = {
      enable = mkEnableOption "everything for games";
      steam.enable = mkEnableOption "Steam";
    };
    strange = mkOption { type = throw "Nobody needs to know."; };
    word = mkOption { type = types.str; };
  };
}
