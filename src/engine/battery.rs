//! What a laptop takes out of its battery. That is the one place where a computer says how much power all of it needs.

use std::path::PathBuf;

use super::kernel::{self, Tree};

/// The batteries that run the computer. A mouse or a headset has one as well, and says that it is only its own.
pub fn find(tree: &Tree) -> Vec<PathBuf> {
    let is =
        |folder: &PathBuf, file: &str, text: &str| kernel::word(folder.join(file)).as_deref() == Some(text);
    let is_own = |folder: &PathBuf| is(folder, "type", "Battery") && !is(folder, "scope", "Device");
    kernel::folder(tree.at("sys/class/power_supply")).into_iter().filter(is_own).collect()
}

/// In watts. Nothing while the computer hangs on a cable.
pub fn power(batteries: &[PathBuf]) -> Option<f64> {
    let of = |folder: &PathBuf| {
        let number = |file: &str| kernel::number::<f64>(folder.join(file));
        let is_in_use = kernel::word(folder.join("status")).as_deref() == Some("Discharging");
        // Some say the power, others only the current. All count in millionths, and some with a minus.
        let current = || Some(number("current_now")? * number("voltage_now")? / 1e6);
        is_in_use.then(|| number("power_now").or_else(current)).flatten().map(|micro| micro.abs() / 1e6)
    };
    batteries.iter().filter_map(of).reduce(|sum, one| sum + one).filter(|&watts| watts > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::kernel::tests::Computer;

    #[test]
    fn power_of_a_laptop() {
        let computer = Computer::new("battery");
        assert_eq!(power(&find(&computer.0)), None);
        let folder = "sys/class/power_supply";
        let first = [("type", "Battery\n"), ("status", "Discharging\n"), ("power_now", "8400000\n")];
        computer.write_all(&format!("{folder}/BAT0"), &first);
        computer.write_all(
            &format!("{folder}/BAT1"),
            &[
                ("type", "Battery\n"),
                ("status", "Discharging\n"),
                ("current_now", "-500000\n"),
                ("voltage_now", "12000000\n"),
            ],
        );
        computer.write_all(&format!("{folder}/AC"), &[("type", "Mains\n"), ("online", "0\n")]);
        let mouse = [("type", "Battery\n"), ("scope", "Device\n"), ("status", "Discharging\n")];
        computer.write_all(&format!("{folder}/hidpp_battery_0"), &mouse);
        let batteries = find(&computer.0);
        assert_eq!((batteries.len(), power(&batteries)), (2, Some(14.4)));
        computer.write(format!("{folder}/BAT0/status"), "Charging\n");
        computer.write(format!("{folder}/BAT1/status"), "Full\n");
        assert_eq!(power(&batteries), None);
    }
}
