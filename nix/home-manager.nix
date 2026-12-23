self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.nix-manager;
  toml = pkgs.formats.toml { };
in
{
  options.programs.nix-manager = {
    enable = lib.mkEnableOption "nix-manager";
    package = lib.mkOption {
      type = lib.types.package;
      # Built with the system's own packages, so nothing is downloaded twice.
      default = pkgs.callPackage "${self}/nix/package.nix" { };
      defaultText = lib.literalMD "nix-manager, built with the system's packages";
      description = "The nix-manager package to install.";
    };
    settings = lib.mkOption {
      inherit (toml) type;
      default = { };
      example.ui.corners = "square";
      description = ''
        Contents of `~/.config/nix-manager/config.toml`. Leave this empty to change settings inside
        nix-manager, because it cannot write to a file that is managed by Nix.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];
    xdg.configFile."nix-manager/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = toml.generate "nix-manager.toml" cfg.settings;
    };
  };
}
