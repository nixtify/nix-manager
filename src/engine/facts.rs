//! What kind of computer this is, for the page that greets.

use std::{fs, os::unix::fs::MetadataExt, path::Path, process::Command, time::Duration};

use super::{
    run,
    storage::{self, Disk},
    store,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub user: String,
    pub host: String,
    /// What it says on the case, or on the mainboard of a computer that somebody built.
    pub model: String,
    /// "NixOS 26.11 (Zokor)"
    pub system: String,
    pub kernel: String,
    pub desktop: String,
    pub shell: String,
    pub processor: String,
    /// How many things the processor can do at once.
    pub threads: usize,
    pub graphics: Vec<String>,
    /// Bytes.
    pub memory: u64,
}

impl Facts {
    pub fn read() -> Self {
        let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
        let word = |path: &str| read(path).trim().to_string();
        let variable = |name: &str| std::env::var(name).unwrap_or_default();
        let accounts = read("/etc/passwd");
        let account = account(&accounts, &variable("USER"), unsafe { libc::getuid() });
        let user = account.first().map_or_else(|| variable("USER"), |name| (*name).to_string());
        let shell = account.last().map_or_else(|| variable("SHELL"), |shell| (*shell).to_string());
        Self {
            system: system(&read("/etc/os-release")),
            host: word("/proc/sys/kernel/hostname"),
            kernel: word("/proc/sys/kernel/osrelease"),
            // Several names mean that later ones are close relatives.
            desktop: with_version(variable("XDG_CURRENT_DESKTOP").split(':').next().unwrap_or_default()),
            shell: with_version(shell.rsplit('/').next().unwrap_or_default()),
            model: model(|name| word(&format!("/sys/class/dmi/id/{name}")))
                .unwrap_or_else(|| word("/proc/device-tree/model").trim_end_matches('\0').into()),
            processor: processor(&read("/proc/cpuinfo")),
            threads: std::thread::available_parallelism().map_or(0, usize::from),
            graphics: graphics(),
            memory: memory(&read("/proc/meminfo")).map_or(0, |(_, all)| all),
            user,
        }
    }
}

/// "fish" → "fish 4.3", from the name of the program in the store, so that nothing has to be started.
fn with_version(name: &str) -> String {
    let programs = Path::new("/run/current-system/sw/bin");
    let names = [name.to_string(), name.to_lowercase()];
    let found =
        names.iter().filter(|name| !name.is_empty()).find_map(|name| store::target(programs.join(name)));
    let version = found.map(|path| store::split_name(&path).1.to_string()).unwrap_or_default();
    format!("{name} {version}").trim().to_string()
}

/// Seconds since the start.
pub fn uptime() -> i64 {
    let text = fs::read_to_string("/proc/uptime").unwrap_or_default();
    text.split('.').next().and_then(|text| text.parse().ok()).unwrap_or(0)
}

/// What is wrong with the computer. Nothing of it is there on a good day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    /// Services that should run and do not.
    pub failed: Vec<String>,
    /// The disk for the kernels, if there is hardly any room left on it.
    pub boot: Option<Disk>,
}

/// A kernel and what starts it need about this much.
const KERNEL: u64 = 80_000_000;

impl Health {
    pub fn read() -> Self {
        let mut command = Command::new("systemctl");
        command.args(["list-units", "--failed", "--plain", "--no-legend", "--no-pager"]);
        run::clean(&mut command);
        let failed = run::read_within(command, Duration::from_secs(3)).unwrap_or_default();
        let device = |path: &str| fs::metadata(path).ok().map(|data| data.dev());
        // Without a disk of its own, the room is the same as that of everything else.
        let is_own = device("/boot").is_some_and(|boot| Some(boot) != device("/"));
        let boot = storage::room("/boot").filter(|disk| is_own && disk.left < KERNEL && disk.size > 0);
        Self { failed: units(&failed), boot }
    }
}

fn units(list: &str) -> Vec<String> {
    let names = list.lines().filter_map(|line| line.split_whitespace().next());
    names.map(|name| name.trim_end_matches(".service").to_string()).collect()
}

/// Vendors of single parts fill the fields for whole computers with nothing in many words.
fn model(field: impl Fn(&str) -> String) -> Option<String> {
    let says_something = |text: &String| {
        let text = text.to_lowercase();
        let empty = ["to be filled", "default string", "system ", "not applicable"];
        let words = ["", "none", "n/a", "unknown", "invalid", "oem", "o.e.m.", "type1productconfigid"];
        !empty.iter().any(|start| text.starts_with(start)) && !words.contains(&text.as_str())
    };
    let vendor = field("sys_vendor");
    // Lenovo has numbers for names, and writes the real name where others have a version.
    let whole = if vendor == "LENOVO" { "product_version" } else { "product_name" };
    let whole = Some(field(whole)).filter(says_something).map(|name| (vendor.clone(), name));
    let part = || Some((field("board_vendor"), Some(field("board_name")).filter(says_something)?));
    let (vendor, name) = whole.or_else(part)?;
    if vendor == "QEMU" {
        return Some("Virtual machine (QEMU)".into());
    }
    let short = match vendor.split([' ', ',']).next().unwrap_or_default() {
        _ if !says_something(&vendor) => "",
        first if name.to_lowercase().starts_with(&first.to_lowercase()) => "",
        "LENOVO" => "Lenovo",
        first => first,
    };
    // "(AMD Ryzen 7040Series)" says something about the processor, which has a line of its own.
    let name = name.split(" (").next().unwrap_or_default();
    Some(format!("{short} {name}").trim().to_string())
}

/// The line about somebody in the list of accounts. Without a name, the number of the user has to do.
pub(super) fn account<'a>(accounts: &'a str, name: &str, id: u32) -> Vec<&'a str> {
    let is_wanted = |parts: &Vec<&str>| {
        if name.is_empty() { parts.get(2) == Some(&&*id.to_string()) } else { parts.first() == Some(&name) }
    };
    accounts.lines().map(|line| line.split(':').collect()).find(is_wanted).unwrap_or_default()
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

/// Bytes in use, and all there are.
pub fn memory(info: &str) -> Option<(u64, u64)> {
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
    fn accounts() {
        let list = "root:x:0:0::/root:/bin/sh\ndemo:x:1000:100::/home/demo:/bin/fish\n";
        assert_eq!(account(list, "demo", 0).last(), Some(&"/bin/fish"));
        assert_eq!(account(list, "", 1000).first(), Some(&"demo"));
        assert!(account(list, "nobody", 0).is_empty());
    }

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
    fn computers_have_names() {
        let name = |fields: &[(&str, &str)]| {
            model(|name| {
                let field = fields.iter().find(|(key, _)| *key == name);
                field.map(|(_, value)| value.to_string()).unwrap_or_default()
            })
        };
        let some = |text: &str| Some(text.to_string());
        let lenovo =
            [("sys_vendor", "LENOVO"), ("product_name", "20XW"), ("product_version", "ThinkPad X1 Carbon")];
        assert_eq!(name(&lenovo), some("Lenovo ThinkPad X1 Carbon"));
        let own = [
            ("product_name", "System Product Name"),
            ("board_vendor", "ASUS Inc."),
            ("board_name", "PRIME B650"),
        ];
        assert_eq!(name(&own), some("ASUS PRIME B650"));
        assert_eq!(
            name(&[("sys_vendor", "Framework"), ("product_name", "Laptop 13 (AMD Ryzen 7040Series)")]),
            some("Framework Laptop 13")
        );
        assert_eq!(
            name(&[("sys_vendor", "HP"), ("product_name", "HP EliteBook 840")]),
            some("HP EliteBook 840")
        );
        assert_eq!(name(&[("product_name", "Default string")]), None);
    }

    #[test]
    fn failed_units_have_short_names() {
        let list =
            "nginx.service loaded failed failed Web server\nmnt-data.mount loaded failed failed /mnt/data\n";
        assert_eq!(units(list), ["nginx", "mnt-data.mount"]);
        assert!(units("").is_empty());
    }

    #[test]
    fn files_of_the_system_are_understood() {
        assert_eq!(system("ID=nixos\nPRETTY_NAME=\"NixOS 26.11 (Zokor)\"\n"), "NixOS 26.11 (Zokor)");
        assert_eq!(memory("MemTotal: 2000 kB\nMemAvailable: 500 kB\n"), Some((1500 * 1024, 2000 * 1024)));
        assert_eq!(memory(""), None);
    }
}
