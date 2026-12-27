# nix-manager: switches
{ ... }:
{
  my.kernel = "latest";
  my.desktops = [ "sway" ];

  # Games
  my.games = {
    enable = true;
    steam.enable = false;
  };
}
