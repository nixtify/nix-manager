# nix-manager: switches
# Everything in here is a value that nobody can work out, but no system needs one of them.
{ lib, config, ... }:
{
  imports = [ ];
  config = {
    my.strange = config.this.is.nowhere;
    my.word = config.this.is.nowhere;
    my.games = lib.mkIf config.my.games.steam.enable { enable = abort "Never"; };
  };
}
