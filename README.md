<p align="center"><img src="data/io.github.nixtify.nix_manager.svg" width="96" alt=""></p>
<h1 align="center">Nix Manager</h1>
<p align="center">Updates, generations and storage of NixOS at a glance.</p>
<p align="center"><img src="data/screenshot.png" alt="The packages that an update brings"></p>

Looks after a NixOS system that is built from a flake, without a terminal. It is a floating panel for Wayland, or an
ordinary window, and follows the colors, corners and font of [Noctalia](https://github.com/noctalia-dev/noctalia) if you
use it.

- **See what an update brings before you take it.** The first list of packages is there in a moment and downloads next to
  nothing. The exact one follows when you ask for it.
- **Choose what to update**: everything, a group, or single sources of your flake.
- **Look before you switch.** A new system is built first. Then you see every change, and switch now, after a restart, or
  not at all.
- **Watch it grow.** The logo of NixOS fills up while packages are downloaded and built. If something fails, you read what is wrong and
  where, not a log.
- **Go back.** Compare generations, return to one, keep the newest ten and remove the rest.
- **Make room.** See what takes how much, and clean up.
- **Programs just for you.** Search all of Nixpkgs while you type, and install, update or remove without a password.

<p align="center"><img src="data/progress.png" alt="The logo of NixOS, which fills up with every finished package"></p>

## Install

Add it to the configuration of your system:

```nix
{
  inputs.nix-manager = {
    url = "github:nixtify/nix-manager";
    inputs.nixpkgs.follows = "nixpkgs"; # share packages with the rest of the system
  };
}
```

Import `inputs.nix-manager.nixosModules.default`, then:

```nix
programs.nix-manager.enable = true;
```

This also tells Polkit about the part that needs a password. Without the module, everything that needs no admin rights
works, but switching to a new system does not. Your desktop needs a Polkit agent, which is what shows the password
dialog. Noctalia has one: switch on "Polkit Agent" in its settings.

<details>
<summary>Home Manager, or only having a look</summary>

`inputs.nix-manager.homeModules.default` installs the program and can set `programs.nix-manager.settings`. Use it
together with the module for NixOS.

To try it without installing:

```bash
nix run github:nixtify/nix-manager
```

</details>

## Use

Start it with `nix-manager`, or go straight to a page with `nix-manager updates`. The pages are `overview`, `updates`,
`generations`, `storage`, `programs`, `system` and `settings`.

It finds your configuration in `/etc/nixos`, or in the folder that `/etc/nxctl.conf` names. Any other folder can be set in
the settings.

| Key | |
|---|---|
| `Ctrl` `1` to `7` | Go to a page |
| `Ctrl` `F` | Search for a program |
| `Ctrl` `R` | Look for updates |
| `Esc` | Back, or close |

A job goes on when you close the window. Open it again to see how far it is.

## What it changes

- **`flake.lock`**, once the new system is built. If a build fails or you stop it, the old file stays.
- **Your generations**, when you switch, go back or remove some.
- **Your own profile**, when you install, update or remove a program.
- **The switches of `features.nix`**, only if your configuration works with `nxctl` and only those that you change.

It never writes anything else into your configuration, and never commits or pushes. New commits of the configuration are
shown, and fetched only when you ask.

## Admin rights

The window runs as you. Only a small helper runs as root, started through Polkit, which asks for your password. It knows
four commands: activate a system, go to a generation, remove generations, and set the boot splash. It takes nothing but
systems from the Nix store.

`programs.nix-manager.afterUpdate` holds commands that the helper runs after it has activated a new system.

## Settings

They are kept in `~/.config/nix-manager/config.toml`. By default, Nix Manager looks for updates when you open it and the
last time is more than an hour ago. Nothing runs in the background.

## Build from source

```bash
nix develop
cargo run
```

## License

[MIT](LICENSE). The [NixOS logo](https://github.com/NixOS/branding) is by Simon Frankau, Tim Cuthbertson and
Daniel Baker, licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), and shown here in other colors.
Nix Manager is not an official part of NixOS.
