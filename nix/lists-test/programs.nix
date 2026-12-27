# nix-manager: programs
{ pkgs, ... }:
{
  environment.systemPackages = with pkgs; [
    # Tools
    plain
    # off: left-out
    stable.older
  ];

  # Games
  programs.gamemode.enable = true;

  # Not free, but allowed
  nixpkgs.config.allowUnfreePackages = [ "agreed" ];
}
