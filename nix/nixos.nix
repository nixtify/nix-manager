self:
{
  config,
  lib,
  options,
  pkgs,
  ...
}:
let
  cfg = config.programs.nix-manager;
  # The folder and the name behind the "#", as in "/home/me/nixos#desk".
  flake = lib.splitString "#" cfg.flake;
in
{
  imports = [
    (import ./programs.nix self)
    ./switches.nix
  ];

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
    flake = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      example = "/home/me/nixos#desk";
      description = ''
        The folder with the flake of this system, if it is not `/etc/nixos`. Behind a `#` can stand which of its systems
        this is. Without that, it is the one with the name of this computer.
      '';
    };
    sourceGroups = lib.mkOption {
      type = lib.types.attrsOf (lib.types.listOf lib.types.str);
      default = { };
      example.desktop = [
        "hyprland"
        "stylix"
      ];
      description = "Inputs of the flake that belong together, so that all of them can be chosen for an update at once.";
    };
    afterUpdate = lib.mkOption {
      type = lib.types.lines;
      default = "";
      example = "touch /var/lib/my-updates";
      description = "Shell commands that run as root after Nix Manager has activated a new system.";
    };
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        # Brings the rules for Polkit along, which asks for the password.
        environment.systemPackages = [ cfg.package ];
        security.polkit.enable = true;
        # Without this, a notification only leads back to the program while that still runs.
        services.dbus.packages = lib.optional cfg.window cfg.package;
        environment.etc = {
          "nix-manager/after-update" = lib.mkIf (cfg.afterUpdate != "") { text = cfg.afterUpdate; };
          "nix-manager/place" = lib.mkIf (cfg.flake != null) {
            text = lib.toShellVars {
              REPO = lib.head flake;
              HOST = lib.last ([ config.networking.hostName ] ++ lib.drop 1 flake);
            };
          };
          "nix-manager/source-groups.json" = lib.mkIf (cfg.sourceGroups != { }) {
            text = builtins.toJSON cfg.sourceGroups;
          };
        };
      }
      # Newer versions of NixOS only have `pkexec` when somebody asks for it.
      (lib.optionalAttrs (options.security.polkit ? enablePkexecWrapper) {
        security.polkit.enablePkexecWrapper = true;
      })
    ]
  );
}
