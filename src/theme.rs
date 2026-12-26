//! Colors and shape, taken from Noctalia when it is there.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use toml::{Table, Value};

use crate::{
    NAME,
    config::{Appearance, Corners, Ui},
    paths,
    util::write_atomic,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(u8, u8, u8);

impl Color {
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.trim().strip_prefix('#')?;
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        Some(Self(part(0)?, part(2)?, part(4)?))
    }

    pub fn mix(self, other: Self, amount: f32) -> Self {
        let blend = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
        Self(blend(self.0, other.0), blend(self.1, other.1), blend(self.2, other.2))
    }

    /// For things that are drawn and not styled.
    pub fn rgba(self, alpha: f32) -> gtk::gdk::RGBA {
        let part = |value: u8| f32::from(value) / 255.0;
        gtk::gdk::RGBA::new(part(self.0), part(self.1), part(self.2), alpha)
    }

    pub fn alpha(self, alpha: f32) -> String {
        format!("rgba({}, {}, {}, {alpha})", self.0, self.1, self.2)
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub primary: Color,
    pub on_primary: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub error: Color,
    pub on_error: Color,
    pub surface: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub surface_low: Color,
    pub surface_container: Color,
    pub surface_highest: Color,
    pub outline: Color,
    pub hover: Color,
    pub on_hover: Color,
}

impl Palette {
    pub fn is_dark(&self) -> bool {
        let brightness = |color: Color| u32::from(color.0) + u32::from(color.1) + u32::from(color.2);
        brightness(self.surface) < brightness(self.on_surface)
    }

    /// Looks up role names as Noctalia uses them. Roles that are missing come from related ones.
    fn from_roles(role: impl Fn(&str) -> Option<Color>) -> Option<Self> {
        let surface = role("surface")?;
        let on_surface = role("on_surface")?;
        let primary = role("primary")?;
        let on_primary = role("on_primary")?;
        let container = role("surface_container").unwrap_or_else(|| surface.mix(on_surface, 0.06));
        let secondary = role("secondary").unwrap_or(primary);
        let tertiary = role("tertiary").unwrap_or(primary);
        Some(Self {
            primary,
            on_primary,
            secondary,
            tertiary,
            error: role("error").unwrap_or(Color(0xed, 0x82, 0x96)),
            on_error: role("on_error").unwrap_or(surface),
            surface,
            on_surface,
            on_surface_variant: role("on_surface_variant").unwrap_or_else(|| on_surface.mix(surface, 0.35)),
            surface_low: role("surface_container_low").unwrap_or_else(|| surface.mix(container, 0.5)),
            surface_container: container,
            surface_highest: role("surface_container_highest")
                .unwrap_or_else(|| container.mix(on_surface, 0.08)),
            outline: role("outline_variant").unwrap_or_else(|| surface.mix(on_surface, 0.2)),
            hover: role("hover").unwrap_or(tertiary),
            on_hover: role("on_hover").or_else(|| role("on_tertiary")).unwrap_or(on_primary),
        })
    }

    fn built_in(dark: bool) -> Self {
        let roles: &[(&str, &str)] = if dark {
            &[
                ("primary", "#f7e9a8"),
                ("on_primary", "#302c1e"),
                ("secondary", "#b3b8ed"),
                ("tertiary", "#a0ddc0"),
                ("on_tertiary", "#1d3029"),
                ("error", "#ed8296"),
                ("on_error", "#3b2029"),
                ("surface", "#15162e"),
                ("on_surface", "#ece9f4"),
                ("surface_container", "#20213d"),
                ("on_surface_variant", "#a5a7c6"),
                ("outline_variant", "#3e4166"),
            ]
        } else {
            &[
                ("primary", "#5058b1"),
                ("on_primary", "#f0eff7"),
                ("secondary", "#555e88"),
                ("tertiary", "#3b4168"),
                ("on_tertiary", "#fff0bd"),
                ("error", "#a53c59"),
                ("on_error", "#f0eff7"),
                ("surface", "#dcddea"),
                ("on_surface", "#292b45"),
                ("surface_container", "#cfd2e4"),
                ("on_surface_variant", "#414765"),
                ("outline_variant", "#a4aac9"),
            ]
        };
        Self::from_roles(|name| Color::parse(roles.iter().find(|(role, _)| *role == name)?.1))
            .expect("the built-in palettes are complete")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The template that this program installs into Noctalia.
    Template,
    /// Colors that Noctalia wrote for another program.
    Shared,
    BuiltIn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub palette: Palette,
    pub source: Source,
    /// 0 is square, 1 the default and 2 extra rounded, as in Noctalia.
    pub corners: f32,
    pub borders: bool,
    pub animations: bool,
    pub font: Option<String>,
    /// Noctalia's own interface scale.
    pub scale: f32,
}

impl Theme {
    pub fn load(ui: &Ui, desktop_is_light: bool) -> Self {
        let shell = noctalia_config();
        let find = |path: [&str; 2]| shell.get(path[0]).and_then(|table| table.get(path[1]));
        let number = |path, fallback: f32| find(path).and_then(number).unwrap_or(fallback);
        let flag = |path, fallback| find(path).and_then(Value::as_bool).unwrap_or(fallback);
        let animations = shell
            .get("shell")
            .and_then(|table| table.get("animation")?.get("enabled")?.as_bool())
            .unwrap_or(true);
        let (palette, source) = match find_palette(ui.appearance) {
            Some(found) => found,
            None => {
                let dark = match ui.appearance {
                    Appearance::Auto => !desktop_is_light,
                    Appearance::Dark => true,
                    Appearance::Light => false,
                };
                (Palette::built_in(dark), Source::BuiltIn)
            }
        };
        Self {
            palette,
            source,
            corners: match ui.corners {
                Corners::Auto => number(["shell", "corner_radius_scale"], 1.0).clamp(0.0, 2.0),
                Corners::Square => 0.0,
                Corners::Rounded => 1.0,
                Corners::Extra => 2.0,
            },
            borders: flag(["shell", "card_borders"], true),
            animations,
            font: find(["shell", "font_family"])
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty() && !name.contains(['"', '\\', '\n', ';', '}']))
                .map(str::to_owned),
            scale: (number(["accessibility", "ui_scale"], 1.0)
                * number(["accessibility", "font_scale"], 1.0))
            .clamp(0.5, 3.0),
        }
    }
}

fn number(value: &Value) -> Option<f32> {
    value.as_float().or_else(|| value.as_integer().map(|number| number as f64)).map(|number| number as f32)
}

/// Folders whose files influence the look, for watching.
pub fn watched() -> Vec<PathBuf> {
    let config = paths::config_home();
    vec![
        config.join(NAME),
        config.join("luciole"),
        config.join("gtk-4.0"),
        noctalia_dir(),
        noctalia_state().parent().map(Path::to_path_buf).unwrap_or_default(),
    ]
}

fn noctalia_home(variable: &str, fallback: PathBuf) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute()).unwrap_or(fallback)
}

pub fn noctalia_dir() -> PathBuf {
    noctalia_home("NOCTALIA_CONFIG_HOME", paths::config_home()).join("noctalia")
}

fn noctalia_state() -> PathBuf {
    noctalia_home("NOCTALIA_STATE_HOME", paths::state_home()).join("noctalia/settings.toml")
}

pub fn has_noctalia() -> bool {
    noctalia_dir().is_dir() || noctalia_state().exists()
}

/// Merges Noctalia's files in the order it uses itself: later files win.
fn noctalia_config() -> Table {
    let mut files = Files::default();
    let system = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
    let system = system.split(':').rev().filter(|directory| !directory.is_empty());
    for directory in system.map(|directory| Path::new(directory).join("noctalia")).chain([noctalia_dir()]) {
        files.known.clear();
        files.read_directory(&directory);
    }
    if let Some(table) = read_table(&noctalia_state()) {
        merge(&mut files.merged, table);
    }
    files.merged
}

fn read_table(path: &Path) -> Option<Table> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// Files that can include each other. As in Noctalia, each counts only once, where it comes first.
#[derive(Default)]
struct Files {
    merged: Table,
    known: HashSet<PathBuf>,
}

impl Files {
    fn read_directory(&mut self, directory: &Path) {
        let mut files: Vec<PathBuf> = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "toml"))
            .collect();
        files.sort();
        files.iter().for_each(|file| self.read(file));
    }

    /// Included files come first, so the file that includes them has the last word.
    fn read(&mut self, path: &Path) {
        if !fs::canonicalize(path).is_ok_and(|path| self.known.insert(path)) {
            return;
        }
        let Some(table) = read_table(path) else { return };
        let includes =
            table.get("include").and_then(|include| include.get("files")).and_then(Value::as_array);
        for include in includes.into_iter().flatten().filter_map(Value::as_str) {
            let target = path.parent().unwrap_or(path).join(paths::expand(include));
            if target.is_dir() { self.read_directory(&target) } else { self.read(&target) }
        }
        merge(&mut self.merged, table);
    }
}

fn merge(into: &mut Table, from: Table) {
    for (key, value) in from {
        match (into.get_mut(&key), value) {
            (Some(Value::Table(old)), Value::Table(new)) => merge(old, new),
            (_, value) => {
                into.insert(key, value);
            }
        }
    }
}

fn find_palette(appearance: Appearance) -> Option<(Palette, Source)> {
    let config = paths::config_home();
    let section = match appearance {
        Appearance::Auto => "colors",
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    };
    for (folder, source) in [(NAME, Source::Template), ("luciole", Source::Shared)] {
        let palette = read_table(&config.join(folder).join("colors.toml")).and_then(|table| {
            let roles = table.get(section)?.as_table()?.clone();
            Palette::from_roles(|name| Color::parse(roles.get(name)?.as_str()?))
        });
        if let Some(palette) = palette {
            return Some((palette, source));
        }
    }
    // This file only knows the current colors, not both variants.
    if appearance != Appearance::Auto {
        return None;
    }
    let css = fs::read_to_string(config.join("gtk-4.0/noctalia.css")).ok()?;
    Some((from_gtk(&css)?, Source::Shared))
}

/// Reads the names that Noctalia's GTK 4 template defines.
fn from_gtk(css: &str) -> Option<Palette> {
    let color = |name: &str| {
        css.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("@define-color ")?.trim_start().strip_prefix(name)?;
            Color::parse(rest.strip_prefix(' ')?.trim_end_matches(';'))
        })
    };
    let variable = |name: &str| {
        css.lines().find_map(|line| Color::parse(line.trim().strip_prefix(name)?.trim_end_matches(';')))
    };
    Palette::from_roles(|role| match role {
        "primary" => color("accent_bg_color"),
        "on_primary" => color("accent_fg_color"),
        "surface" => color("window_bg_color"),
        "on_surface" => color("window_fg_color"),
        "surface_container" => color("card_bg_color"),
        "error" => color("error_bg_color"),
        "on_error" => color("error_fg_color"),
        "secondary" => variable("--success-color:"),
        "tertiary" => variable("--warning-color:"),
        _ => None,
    })
}

const ROLES: [&str; 19] = [
    "primary",
    "on_primary",
    "secondary",
    "on_secondary",
    "tertiary",
    "on_tertiary",
    "error",
    "on_error",
    "surface",
    "on_surface",
    "on_surface_variant",
    "surface_container_low",
    "surface_container",
    "surface_container_high",
    "surface_container_highest",
    "outline_variant",
    "hover",
    "on_hover",
    "shadow",
];

/// What Noctalia fills in whenever its colors change.
fn template() -> String {
    let mut text = format!("# Written by Noctalia for {NAME}.\n");
    for (section, mode) in [("colors", "default"), ("dark", "dark"), ("light", "light")] {
        text.push_str(&format!("\n[{section}]\n"));
        for role in ROLES {
            text.push_str(&format!("{role} = \"{{{{colors.{role}.{mode}.hex}}}}\"\n"));
        }
    }
    text
}

fn template_entry() -> String {
    format!(
        "# Lets {NAME} follow Noctalia's colors. Delete this file to stop that.\n\
         [theme.templates.user.{NAME}]\n\
         input_path = \"templates/{NAME}.toml\"\n\
         output_path = \"$XDG_CONFIG_HOME/{NAME}/colors.toml\"\n"
    )
}

/// Adds two files to Noctalia's configuration. It notices them by itself.
pub fn connect() -> anyhow::Result<()> {
    let directory = noctalia_dir();
    let file = format!("{NAME}.toml");
    write_atomic(&directory.join("templates").join(&file), template().as_bytes(), 0o644)?;
    write_atomic(&directory.join(&file), template_entry().as_bytes(), 0o644)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Scratch;

    #[test]
    fn colors_are_parsed_and_mixed() {
        let black = Color::parse("#000000").unwrap();
        let white = Color::parse(" #ffffff").unwrap();
        assert_eq!(black.mix(white, 0.5).to_string(), "#808080");
        assert_eq!(Color::parse("#fff"), None);
        assert_eq!(Color::parse("#ggäa"), None);
    }

    #[test]
    fn later_files_win_but_keep_their_neighbours() {
        let mut merged: Table = "[shell]\ncorner_radius_scale = 2\nfont_family = \"Inter\"".parse().unwrap();
        merge(&mut merged, "[shell]\ncorner_radius_scale = 0.0".parse().unwrap());
        assert_eq!(number(&merged["shell"]["corner_radius_scale"]), Some(0.0));
        assert_eq!(merged["shell"]["font_family"].as_str(), Some("Inter"));
    }

    #[test]
    fn every_file_is_read_once() {
        let scratch = Scratch::new("theme-include");
        // Each of them includes all of them.
        for number in 0..40 {
            let text = format!("last = {number}\nn{number} = 1\n[include]\nfiles = [\".\", \"none\"]\n");
            fs::write(scratch.0.join(format!("{number:02}.toml")), text).unwrap();
        }
        let mut files = Files::default();
        files.read_directory(&scratch.0);
        // The first one includes the others, so it has the last word.
        assert_eq!(files.merged["last"].as_integer(), Some(0));
        assert_eq!((files.known.len(), files.merged.len()), (40, 42));
    }

    #[test]
    fn the_gtk_template_is_understood() {
        let css = "@define-color accent_bg_color #112233;\n@define-color accent_fg_color #ffffff;\n\
                   @define-color window_bg_color #000000;\n@define-color window_fg_color #eeeeee;\n";
        assert_eq!(from_gtk(css).unwrap().primary.to_string(), "#112233");
        assert!(from_gtk("").is_none());
    }

    #[test]
    fn the_template_yields_every_role() {
        let filled = template().replace("{{", "").replace("}}", "");
        let table: Table = filled.parse().unwrap();
        for section in ["colors", "dark", "light"] {
            assert_eq!(table[section].as_table().unwrap().len(), ROLES.len());
        }
        assert!(template_entry().parse::<Table>().is_ok());
    }
}
