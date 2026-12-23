# nix-manager

Updates, generations and storage of NixOS at a glance. Rust, GTK 4, one process.

## Layout

- `src/ui/`: the window. `mod.rs` holds the state and runs jobs, `window.rs` builds both window modes, `style.rs`
  writes the CSS, `widgets.rs` has the building blocks, and each page has its own file.
- `src/theme.rs`: colors and shape from Noctalia.
- `src/config.rs`: settings in `~/.config/nix-manager/config.toml`.
- `nix/`, `data/`: packages.

## Rules

- Sizes and colors come from `style.rs`, `px()` and the theme. No fixed values elsewhere.
- Slow work runs through `App::start` or `background`, never in the thread of the window.
- Text is drawn without hinting (`whole_letters`). Without that, GTK cuts letters off at the top.
- The window stays usable at half and a third of a monitor.
- Interface texts are short and plain English.

## Commands

```bash
nix develop
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
nix flake check
```
