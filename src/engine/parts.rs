//! Where people would look for a package: is it a part of the system, one of their programs, or something that came along
//! with those?

use super::store::Change;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// What starts the computer, talks to its devices and keeps everything else running.
    System,
    /// What somebody has chosen.
    Own,
    Rest,
}

/// Names of the parts of a system. Whoever builds a desktop has never chosen most of them.
const NAMES: &[&str] = &[
    "acl",
    "apparmor",
    "avahi",
    "bash",
    "bash-interactive",
    "bluez",
    "btrfs-progs",
    "bzip2",
    "coreutils",
    "coreutils-full",
    "cpio",
    "cryptsetup",
    "cups",
    "curl",
    "dbus",
    "dbus-broker",
    "dhcpcd",
    "diffutils",
    "dosfstools",
    "e2fsprogs",
    "efibootmgr",
    "findutils",
    "fontconfig",
    "fuse",
    "fwupd",
    "gawk",
    "getent",
    "glibc",
    "glibc-locales",
    "gnugrep",
    "gnupatch",
    "gnused",
    "gnutar",
    "grub",
    "gzip",
    "iproute2",
    "iptables",
    "iputils",
    "iwd",
    "kbd",
    "kexec-tools",
    "kmod",
    "less",
    "libcap",
    "libinput",
    "limine",
    "lvm2",
    "mdadm",
    "mesa",
    "modemmanager",
    "ncurses",
    "networkmanager",
    "nftables",
    "nix",
    "openresolv",
    "openssh",
    "openssl",
    "perl",
    "pipewire",
    "plymouth",
    "polkit",
    "power-profiles-daemon",
    "procps",
    "pulseaudio",
    "rtkit",
    "sddm",
    "shadow",
    "sudo",
    "systemd",
    "tzdata",
    "udisks",
    "upower",
    "util-linux",
    "which",
    "wireplumber",
    "wpa_supplicant",
    "xwayland",
    "xz",
    "zfs-kernel",
    "zfs-user",
    "zstd",
];
/// Whatever follows these belongs to them.
const FAMILIES: &[&str] = &["linux", "nvidia", "nixos", "microcode"];

impl Part {
    pub const ALL: [Self; 3] = [Self::System, Self::Own, Self::Rest];

    pub fn of(change: &Change) -> Self {
        let name = change.name.to_lowercase();
        let is_family = |family: &&&str| {
            name.strip_prefix(**family)
                .is_some_and(|rest| !rest.starts_with(|letter: char| letter.is_alphabetic()))
        };
        if NAMES.contains(&name.as_str()) || FAMILIES.iter().any(|family| is_family(&family)) {
            Self::System
        } else if change.is_chosen {
            Self::Own
        } else {
            Self::Rest
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Own => "Your programs",
            Self::Rest => "Everything else",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::store::Kind;

    #[test]
    fn everything_has_a_place() {
        let part = |name: &str, is_chosen: bool| {
            let kind = Kind::Updated;
            let (before, after) = Default::default();
            Part::of(&Change { name: name.into(), kind, before, after, growth: 0, is_chosen })
        };
        for name in ["linux", "linux-zen", "linux-firmware", "nvidia-x11", "NetworkManager", "systemd"] {
            assert_eq!(part(name, true), Part::System, "{name}");
        }
        assert_eq!((part("firefox", true), part("libheif", false)), (Part::Own, Part::Rest));
        assert_eq!((part("linuxwave", true), part("nixos-rebuild", false)), (Part::Own, Part::System));
    }
}
