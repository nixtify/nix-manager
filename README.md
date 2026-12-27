<p align="center"><img src="data/io.github.nixtify.nix_manager.svg" width="96" alt=""></p>
<h1 align="center">Nix Manager</h1>
<p align="center">Graphical manager for NixOS systems that are built from a flake.</p>
<p align="center"><img src="data/screenshot.png" alt="The Overview with facts about the computer, updates, store, generations and shortcuts"></p>

- **Overview**: facts about the computer like in a fetch program, processor, memory, graphics card (AMD and NVIDIA) and
  disk live, and what Nix has to say about updates, generations and the store.
- **Updates**: the inputs of your flake, the new commits of each one, and the packages that change. Update all of them, a
  group or one, and ignore those you do not want to hear about.
- **Generations**: a timeline with the differences between systems. Switch to an older one or remove those that you do not
  need.
- **Storage**: what uses the space in the Nix store, and cleaning it up.
- **Programs**: search Nixpkgs, and see what a program is, how it looks, how much comes with it and why it is there. Add
  it to your configuration, switch it off or take it out, and build all of that at once. Or install it only for your
  user.
- **Dots**: the folders of `~/.config` that several computers share, for configurations that work with `dots`. See what
  has changed here and there, bring both sides together, and get an earlier version back.
- **Performance**: processor, graphics card, memory, disks and network, and all programs with what they need. It shows
  which programs still run an old version after an update, and can halt or end them.
- **System**: the settings of your configuration that you want to switch with a click. You decide which these are.

An update is built first. Then you see every change and decide whether to switch now, after a restart or not at all.
While it is built, you see each step with its numbers, and a logo of NixOS fills up with the finished packages.

If something goes wrong, you read what happened, why, what helps, and whether anything was changed. Some problems are
found before the build starts, such as a file that Git does not know or a disk that is too full. If one source is to
blame, you can update the others. If it is one of your programs, one button switches it off and builds everything else.

The window is made for Wayland. It follows the colors, corners and font of
[Noctalia](https://github.com/noctalia-dev/noctalia) if you use it.

<p align="center"><img src="data/progress.png" alt="A running update with its steps and numbers, next to a logo of NixOS that fills up"></p>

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
<summary>Home Manager, or trying it first</summary>

`inputs.nix-manager.homeModules.default` installs the program and can set `programs.nix-manager.settings`. Use it
together with the module for NixOS.

To try it without installing:

```bash
nix run github:nixtify/nix-manager
```

</details>

## Your programs

Nix Manager shows the programs that you have chosen, and leaves everything else in your configuration alone. They stand in
a file of their own, `programs.nix`:

```nix
# nix-manager: programs
{ pkgs, ... }:
{
  environment.systemPackages = with pkgs; [
    # Browser
    firefox

    # Gaming
    stable.lutris
    # off: bottles
  ];

  # Gaming
  programs.steam.enable = true;

  # Not free, but allowed
  nixpkgs.config.allowUnfreePackages = [ "steam" "steam-unwrapped" ];
}
```

That is a module for NixOS like any other. It works without Nix Manager too, and you can change it by hand at any time.

- The first line tells Nix Manager that this file is a list. It changes no other.
- A remark such as `# Gaming` below an empty line is a category.
- `# off:` before a program leaves it out. It stays in the file, and is gone after the next rebuild.
- `stable.` before a program takes it from the stable release of NixOS. This needs `programs.nix-manager.enable`.
- Some programs need a module of NixOS in place of a package, such as Steam. They stand below the list.

To start, put the file into your configuration and import it: `imports = [ ./programs.nix ];`. The page Programs makes an
empty one for you and shows this line. What belongs into it is up to you: a browser does, `ffmpeg` probably not.

There can be one list for all computers and one for each. A list in `hosts/desk/` is only for the computer `desk`. A program
is in the system if it is on in one of them.

## Your switches

The page System works the same way. You choose the settings that are switches, and write them into a file of their own,
such as `switches.nix`:

```nix
# nix-manager: switches
{ ... }:
{
  # Desktop
  my.desktop.compositors = [ "niri" "sway" ];
  my.desktop.defaultSession = "niri";

  # Gaming
  programs.steam.enable = true;
  programs.gamemode.enable = false; # More power for games
}
```

This is a module for NixOS too, and any module of yours becomes such a file with the first line at its top. The page can
also make a first one for you, and shows the line that imports it. Options of your own work like those of NixOS.

- Whatever is set to `true` or `false`, to a text or to a list of texts is on the page. Everything else in the file stays
  as it is and is not shown.
- Categories work as in the lists of programs.
- A remark behind a setting is what the page says about it. Without one, it takes the description of the option.
- What stands below a switch belongs to it: `my.games.steam.enable` is a part of `my.games.enable`.
- A text can be chosen if its option allows only some, like one with `types.enum`.
- If a list and a single text have the same choices, the text is always one of the list.

Descriptions, choices and what your system uses right now need `programs.nix-manager.enable`, and one rebuild with the
file. Until then you can switch what is on or off.

## Use

```bash
nix-manager                # open the window
nix-manager updates        # open it on a page
nix-manager panel          # open the side panel, or close it
nix-manager panel updates  # open the side panel on a page
```

The pages are `overview`, `updates`, `generations`, `storage`, `programs`, `dots`, `performance`, `system` and
`settings`. The side panel is a good fit for a key of your compositor. It closes with `Esc` or a click beside it.

It finds your configuration in `/etc/nixos`. If it is somewhere else, choose the folder in the settings, or let the system
say it:

```nix
programs.nix-manager.flake = "/home/me/nixos"; # or "/home/me/nixos#desk", if the computer has another name there
```

Without that, it takes the folder in `NH_FLAKE` or `FLAKE`. Inputs that you like to update together can have a name:

```nix
programs.nix-manager.sourceGroups.desktop = [ "niri" "stylix" ];
```

| Key | |
|---|---|
| `Ctrl` `1` to `8` | Go to a page, in the order of the navigation |
| `Ctrl` `,` | Settings |
| `Ctrl` `F` or `/` | Search in a page, or for a program |
| `Ctrl` `R` | Look for updates |
| `Ctrl` `B` | Rebuild without updates |
| `Ctrl` `O` | Open the folder of the configuration |
| `1` to `7` | Performance: make a part of it large, or small again |
| `T` or `Delete` | Performance: end the chosen program, after a question |
| `Esc` | Back, or close |

A job goes on when you close the window. Open it again to see how far it is.

## In a terminal

`nix-manager-tui` is the same for a terminal, also over SSH or on a computer without a desktop. It has your programs, your
switches, updates and generations, and writes the same files. `nix-manager` starts it when there is no desktop.

<p align="center"><img src="data/terminal.png" alt="The programs by category in a terminal, with what is known about one of them"></p>

```bash
nix-manager-tui                # the configuration of this computer
nix-manager-tui ~/nixos#desk   # another one
```

The keys stand at the bottom, and `?` shows all of them. Everything that you change is kept until you build it with `b`.

`w` writes the changes into your configuration and builds nothing. So you can choose the programs of a computer before
you install it, from the installer of NixOS and without Nix Manager in the configuration:

```bash
nix run --extra-experimental-features "nix-command flakes" github:nixtify/nix-manager#nix-manager-tui -- /mnt/etc/nixos#desk
```

For a system without a desktop, leave out the window and everything of GTK:

```nix
programs.nix-manager = {
  enable = true;
  window = false;
};
```

## Settings

They are kept in `~/.config/nix-manager/config.toml` and apply at once.

- **Style**: Console has frames with their title in the line and data in monospace. Open has filled cards and more space.
- **Logo**: made of letters, pixels or triangles, or plain.
- **Window**: floating above the others, an ordinary window, or a panel at the left or right side of the screen.
- **Colors, corners and size**: those of the desktop, or your own.
- **Pages**: Programs, Dots, Performance and System can be left out of the navigation.
- **Pictures of programs**: their icons and screenshots can be left out. Then nothing is asked of `search.nixos.org`.
- **Jobs**: how much is shown while one runs, how long their history stays, whether a notification says how they ended,
  and whether names are taken out of reports.

A value that means nothing is said at its setting, and all others still count.

By default, Nix Manager looks for updates when you open it and the last check is more than an hour old.

## Bars and scripts

`nix-manager status` prints one line of JSON. It only reads what is known already, so it needs no network and is done at
once. `nix-manager check` looks for updates first. It fails if no source answers.

```json
{"updates":2,"sources":["home-manager","nixpkgs"],"packages":184,"checked":1798033855,"waiting":false,"restart":false,"generation":42,"store":48318382080,"failed":null,"silent":[],"problem":null}
```

| | |
|---|---|
| `updates`, `sources` | Inputs with something new |
| `packages` | Packages that change, or `null` until the window has worked it out |
| `checked` | Time of the last check in seconds since 1970 |
| `waiting` | A new system is built and not in use yet |
| `restart` | The running system needs a restart |
| `generation` | The one that runs |
| `store` | Size of the Nix store in bytes, or `null` until the window has measured it |
| `failed` | The last job that did not work, until you close it in the window: `job`, `title`, `reason`, `changed` and `time` |
| `silent` | Inputs that did not answer, so nobody knows whether they have something new |
| `problem` | Why the inputs cannot be read, or `null` |

### Noctalia

There is a plugin for Noctalia 5 with a widget for the bar and a tile for the control center. The widget shows the number
of updates, and an exclamation mark if a job did not work. A click opens the side panel, a right click opens it on the
page Updates. It looks for updates every six hours, which can be changed in its settings.

The Home Manager module adds it:

```nix
programs.nix-manager.noctalia.enable = true;
```

Without the module, link `share/noctalia/plugins/nix-manager` of the package to
`~/.local/share/noctalia/plugins/nix-manager`. Then enable it and add the widget "Nix Manager" to your bar:

```bash
noctalia msg plugins enable nixtify/nix-manager
```

## What it changes

- **`flake.lock`**, once the new system is built. If a build fails or you stop it, the old file stays. New commits that
  you get can bring their own, but never replace one that you have not committed.
- **Your generations**, when you switch, go back or remove some.
- **Your own profile**, when you install, update or remove a program.
- **Your files with switches**, only the values that you change.
- **Your lists of programs**, one line for each change. A new file of either kind is made known to Git with `git add`.
- **The dots**, only if your configuration works with `dots` and only when you ask. A sync commits what has changed in
  the folder `config/` of its repository and pushes it. Other commits go along only after a yes, and what is replaced is
  kept in `~/.local/state/nix-manager/dots`. What others have changed in the rest of the repository comes with their
  dots, and the page says so before.

It never writes anything else into your configuration, and never commits or pushes anything else. New commits of the
configuration are shown, and fetched only when you ask.

## Admin rights

The window runs as you, and so does the program for the terminal. Only a small helper runs as root, started through
Polkit, which asks for your password. In a terminal, `sudo` can do that too. It knows
four commands: activate a system, go to a generation, remove generations, and set the boot splash. It takes nothing but
systems from the Nix store.

`programs.nix-manager.afterUpdate` holds commands that the helper runs after it has activated a new system.

## How it works

- The first list of packages is a guess. It compares your system with the list of packages that belongs to the new version
  of Nixpkgs, so it is there in a moment and downloads little. The exact list comes from Nix, when you ask for it or
  with every update.
- An update writes the new versions into a copy of `flake.lock` and builds the system from it. The copy replaces the file
  after the build.
- Icons and screenshots of programs come from `search.nixos.org`, for the channel of your configuration. Which program
  has which pictures is one download for all of them. The pictures follow one by one when you see them, so the server
  can tell from that which programs you look at. They stay in the cache and are not asked for again.
- Differences between systems come from `nix path-info`, which knows what each system consists of.
- There is one process. It ends when the window is closed and no job runs. If a job ended without a window, the program
  stays for up to an hour, because most desktops only pass on a click on its notification while it runs.
- Every job leaves a record below `~/.local/state/nix-manager/history`, with all that Nix said and without the passwords
  that are recognized. A failure is shown until you close it, also after a restart. "Copy" makes a report of it that also
  leaves out names, computers and private addresses, unless you want them in it. Read it before you share it.

## Build from source

```bash
nix develop
cargo run
```

## License

[MIT](LICENSE). The [NixOS logo](https://github.com/NixOS/branding) is by Simon Frankau, Tim Cuthbertson and
Daniel Baker, licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), and shown here in other
colors, also as a small font for the bar of Noctalia.
Nix Manager is not an official part of NixOS.
