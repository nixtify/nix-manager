# nix-manager: programs
{ pkgs, ... }:
{
  environment.systemPackages = with pkgs; [
    agreed
  ];
}
