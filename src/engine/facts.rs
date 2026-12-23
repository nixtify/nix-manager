//! What kind of computer this is, for the page that greets.

use std::{fs, path::Path, process::Command};

use super::run;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub user: String,
    pub host: String,
    /// "NixOS 26.11 (Zokor)"
    pub system: String,
    pub kernel: String,
    pub desktop: String,
    pub shell: String,
    pub processor: String,
    pub graphics: Vec<String>,
    /// Bytes in use, and all there are.
    pub memory: Option<(u64, u64)>,
    /// Seconds since the start.
    pub uptime: i64,
}

impl Facts {
    pub fn read() -> Self {
        let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
        let word = |path: &str| read(path).trim().to_string();
        let variable = |name: &str| std::env::var(name).unwrap_or_default();
        let user = variable("USER");
        let accounts = read("/etc/passwd");
        let shell = accounts
            .lines()
            .find(|line| line.split(':').next() == Some(&user))
            .and_then(|line| line.rsplit(':').next())
            .map_or_else(|| variable("SHELL"), str::to_string);
        Self {
            system: system(&read("/etc/os-release")),
            host: word("/proc/sys/kernel/hostname"),
            kernel: word("/proc/sys/kernel/osrelease"),
            // Several names mean that later ones are close relatives.
            desktop: variable("XDG_CURRENT_DESKTOP").split(':').next().unwrap_or_default().into(),
            shell: shell.rsplit('/').next().unwrap_or_default().into(),
            processor: processor(&read("/proc/cpuinfo")),
            graphics: graphics(),
            memory: memory(&read("/proc/meminfo")),
            uptime: read("/proc/uptime").split('.').next().and_then(|text| text.parse().ok()).unwrap_or(0),
            user,
        }
    }
}

fn system(release: &str) -> String {
    let field = |name: &str| {
        let line = release.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
        line.unwrap_or_default().trim_matches('"').to_string()
    };
    field("PRETTY_NAME")
}

/// The name without everything that only lawyers and shops need.
fn processor(info: &str) -> String {
    let name = info.lines().find_map(|line| line.strip_prefix("model name")?.split_once(':'));
    let Some((_, name)) = name else { return String::new() };
    let name = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let name = name.split(" @").next().unwrap_or_default().split(" with ").next().unwrap_or_default();
    let name = name.split(" w/ ").next().unwrap_or_default();
    let is_noise = |word: &&str| {
        matches!(*word, "CPU" | "Processor")
            || word.ends_with("-Core")
            || word.ends_with("th")
            || *word == "Gen"
    };
    name.split_whitespace().filter(|word| !is_noise(word)).collect::<Vec<_>>().join(" ")
}

fn memory(info: &str) -> Option<(u64, u64)> {
    let field = |name: &str| -> Option<u64> {
        let line = info.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?;
        line.split_whitespace().next()?.parse::<u64>().ok().map(|kilobytes| kilobytes * 1024)
    };
    let all = field("MemTotal")?;
    Some((all.saturating_sub(field("MemAvailable")?), all))
}

/// Asks the list of hardware that belongs to systemd. Without it nothing is shown.
fn graphics() -> Vec<String> {
    let mut found = Vec::new();
    for number in 0..8 {
        let path = format!("/sys/class/drm/card{number}/device/modalias");
        let Ok(alias) = fs::read_to_string(Path::new(&path)) else { continue };
        let mut command = Command::new("systemd-hwdb");
        command.args(["query", alias.trim()]);
        if let Some(name) = run::read(command).ok().and_then(|answer| card(&answer))
            && !found.contains(&name)
        {
            found.push(name);
        }
    }
    found
}

/// "NVIDIA Corporation" and "AD102 [GeForce RTX 4090]" → "NVIDIA GeForce RTX 4090"
fn card(answer: &str) -> Option<String> {
    let field = |name: &str| answer.lines().find_map(|line| line.trim().strip_prefix(name));
    let model = field("ID_MODEL_FROM_DATABASE=")?;
    let vendor = field("ID_VENDOR_FROM_DATABASE=").unwrap_or_default();
    let vendor = match vendor {
        _ if vendor.contains("AMD") => "AMD",
        _ => vendor.split([' ', ',']).next().unwrap_or_default(),
    };
    // What people know is in brackets. Several cards can share one entry, and the first one says enough.
    let model = model.split_once('[').and_then(|(_, rest)| rest.split(']').next()).unwrap_or(model);
    let model = model.split(" / ").next().unwrap_or(model);
    Some(format!("{vendor} {model}").trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_short() {
        let name = |text: &str| processor(&format!("processor\t: 0\nmodel name\t: {text}\n"));
        assert_eq!(name("AMD Ryzen 7 7800X3D 8-Core Processor"), "AMD Ryzen 7 7800X3D");
        assert_eq!(name("13th Gen Intel(R) Core(TM) i7-1360P"), "Intel Core i7-1360P");
        assert_eq!(name("Intel(R) Core(TM) i5-8250U CPU @ 1.60GHz"), "Intel Core i5-8250U");
        assert_eq!(name("AMD Ryzen 5 7640U w/ Radeon 760M Graphics"), "AMD Ryzen 5 7640U");
        let answer =
            "ID_VENDOR_FROM_DATABASE=NVIDIA Corporation\nID_MODEL_FROM_DATABASE=AD102 [GeForce RTX 4090]\n";
        assert_eq!(card(answer).unwrap(), "NVIDIA GeForce RTX 4090");
        let answer = "ID_VENDOR_FROM_DATABASE=Advanced Micro Devices, Inc. [AMD/ATI]\nID_MODEL_FROM_DATABASE=Navi 31 [Radeon RX 7900 XT/7900 XTX]\n";
        assert_eq!(card(answer).unwrap(), "AMD Radeon RX 7900 XT/7900 XTX");
        assert_eq!(card(""), None);
    }

    #[test]
    fn files_of_the_system_are_understood() {
        assert_eq!(system("ID=nixos\nPRETTY_NAME=\"NixOS 26.11 (Zokor)\"\n"), "NixOS 26.11 (Zokor)");
        assert_eq!(memory("MemTotal: 2000 kB\nMemAvailable: 500 kB\n"), Some((1500 * 1024, 2000 * 1024)));
        assert_eq!(memory(""), None);
    }
}
