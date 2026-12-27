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
      default = pkgs.callPackage "${self}/nix/package.nix" { withWindow = cfg.window; };
      defaultText = lib.literalMD "nix-manager, built with the system's packages";
      description = "The nix-manager package to install.";
    };
    window = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Whether to install the window. Without it, there is only `nix-manager-tui`, for a computer without a desktop.
      '';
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
    noctalia.enable = lib.mkEnableOption "" // {
      description = ''
        Whether to add the plugin for Noctalia: a bar widget with the number of updates and a tile for the
        control center. Enable `nixtify/nix-manager` in the settings of Noctalia afterwards.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ cfg.package ];
    xdg.configFile."nix-manager/config.toml" = lib.mkIf (cfg.settings != { }) {
      source = toml.generate "nix-manager.toml" cfg.settings;
    };
    xdg.dataFile = {
      # Without this, a notification only leads back to the program while that still runs.
      "dbus-1/services/io.github.nixtify.nix_manager.service" = lib.mkIf cfg.window {
        source = "${cfg.package}/share/dbus-1/services/io.github.nixtify.nix_manager.service";
      };
      "noctalia/plugins/nix-manager" = lib.mkIf cfg.noctalia.enable {
        source = "${cfg.package}/share/noctalia/plugins/nix-manager";
      };
    };
  };
}
