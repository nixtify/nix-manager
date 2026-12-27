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
in
{
  imports = [ (import ./programs.nix self) ];

  options.programs.nix-manager = {
    enable = lib.mkEnableOption "nix-manager";
    package = lib.mkOption {
      type = lib.types.package;
      # Built with the system's own packages, so nothing is downloaded twice.
      default = pkgs.callPackage "${self}/nix/package.nix" { };
      defaultText = lib.literalMD "nix-manager, built with the system's packages";
      description = "The nix-manager package to install.";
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
        services.dbus.packages = [ cfg.package ];
        environment.etc."nix-manager/after-update" = lib.mkIf (cfg.afterUpdate != "") {
          text = cfg.afterUpdate;
        };
      }
      # Newer versions of NixOS only have `pkexec` when somebody asks for it.
      (lib.optionalAttrs (options.security.polkit ? enablePkexecWrapper) {
        security.polkit.enablePkexecWrapper = true;
      })
    ]
  );
}
