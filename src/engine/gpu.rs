//! How busy the graphics card is. AMD says so in files of the kernel, NVIDIA in a library that comes with its driver.
//! Cards of Intel tell this to nobody but the administrator, so they are left out.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    fs,
    path::{Path, PathBuf},
    ptr,
};

/// A card with less memory of its own than this borrows from the computer, and that part counts as well.
const SMALL: u64 = 3 << 30;

/// One look at a card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// From 0 to 1.
    pub busy: f64,
    /// Bytes in use, and all there are.
    pub memory: (u64, u64),
    pub temperature: Option<f64>,
    /// The card is switched off until something needs it.
    pub sleeps: bool,
}

type AskLoad = unsafe extern "C" fn(*mut c_void, *mut [c_uint; 2]) -> c_int;
type AskMemory = unsafe extern "C" fn(*mut c_void, *mut [u64; 3]) -> c_int;
type AskTemperature = unsafe extern "C" fn(*mut c_void, c_int, *mut c_uint) -> c_int;

pub struct Card {
    /// Its folder below `/sys`.
    folder: PathBuf,
    kind: Kind,
    /// All of its memory, for as long as it sleeps.
    size: u64,
}

enum Kind {
    Amd {
        sensor: Option<PathBuf>,
    },
    /// The library stays closed until the card is awake.
    Nvidia(Option<Library>),
}

impl Card {
    /// The largest card that can be asked. That is the one that games and models run on.
    pub fn find() -> Option<Self> {
        Self::find_in(Path::new("/sys/class/drm"))
    }

    fn find_in(folder: &Path) -> Option<Self> {
        let cards = (0..8).map(|number| folder.join(format!("card{number}/device")));
        // A card that is awake is the one in use.
        cards.filter_map(Self::open).max_by_key(|card| (!card.sleeps(), card.size))
    }

    fn open(folder: PathBuf) -> Option<Self> {
        let vendor = fs::read_to_string(folder.join("vendor")).ok()?;
        let kind = match vendor.trim() {
            "0x1002" if folder.join("gpu_busy_percent").exists() => {
                let sensors = fs::read_dir(folder.join("hwmon")).into_iter().flatten().flatten();
                Kind::Amd { sensor: sensors.map(|entry| entry.path().join("temp1_input")).next() }
            }
            "0x10de" if Library::is_there() => Kind::Nvidia(None),
            _ => return None,
        };
        let mut card = Self { folder, kind, size: 0 };
        card.size = match card.kind {
            Kind::Amd { .. } => card.memory().1,
            // Its size is only known to the library, and it is never the small one.
            Kind::Nvidia(_) => u64::MAX,
        };
        Some(card)
    }

    /// Laptops switch a card off while nobody needs it. A question would wake it up and cost battery.
    fn sleeps(&self) -> bool {
        fs::read_to_string(self.folder.join("power/runtime_status"))
            .is_ok_and(|state| state.trim() == "suspended")
    }

    pub fn look(&mut self) -> Option<Load> {
        if self.sleeps() {
            if let Kind::Nvidia(library) = &mut self.kind {
                // An open library would keep it awake.
                *library = None;
            }
            let size = if self.size == u64::MAX { 0 } else { self.size };
            return Some(Load { memory: (0, size), sleeps: true, ..Load::default() });
        }
        if let Kind::Nvidia(library) = &mut self.kind {
            if library.is_none() {
                let address = fs::canonicalize(&self.folder).ok()?;
                *library = Library::open(address.file_name()?.to_str()?);
            }
            let load = library.as_ref()?.look()?;
            self.size = load.memory.1;
            return Some(load);
        }
        let Kind::Amd { sensor } = &self.kind else { return None };
        Some(Load {
            busy: (self.number("gpu_busy_percent")? as f64 / 100.0).clamp(0.0, 1.0),
            memory: self.memory(),
            temperature: sensor.as_deref().and_then(super::vitals::degrees),
            sleeps: false,
        })
    }

    fn number(&self, file: &str) -> Option<u64> {
        fs::read_to_string(self.folder.join(file)).ok()?.trim().parse().ok()
    }

    fn memory(&self) -> (u64, u64) {
        let of = |kind: &str| {
            let number = |what: &str| self.number(&format!("mem_info_{kind}_{what}")).unwrap_or(0);
            (number("used"), number("total"))
        };
        let own = of("vram");
        // A part of a processor has a small piece for itself, which is always nearly full, and takes the rest from the
        // memory of the computer.
        let shared = if own.1 < SMALL { of("gtt") } else { (0, 0) };
        (own.0 + shared.0, own.1 + shared.1)
    }
}

/// The part of NVML that is needed here, as `nvml.h` describes it.
struct Library {
    handle: *mut c_void,
    device: *mut c_void,
    load: AskLoad,
    memory: AskMemory,
    temperature: Option<AskTemperature>,
}

// The library may be used from every thread, and only one has it at a time.
unsafe impl Send for Library {}

const PLACES: [&CStr; 2] = [c"libnvidia-ml.so.1", c"/run/opengl-driver/lib/libnvidia-ml.so.1"];

impl Library {
    fn load() -> Option<*mut c_void> {
        PLACES.iter().find_map(|place| {
            let handle = unsafe { libc::dlopen(place.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            (!handle.is_null()).then_some(handle)
        })
    }

    fn is_there() -> bool {
        Self::load().is_some_and(|handle| unsafe { libc::dlclose(handle) == 0 })
    }

    /// `address` is where the card is, like "0000:01:00.0".
    fn open(address: &str) -> Option<Self> {
        let address = CString::new(address).ok()?;
        let handle = Self::load()?;
        // Safety: the types are those of `nvml.h`, and the pointers live longer than the calls.
        unsafe {
            let find = |name: &CStr| {
                let found = libc::dlsym(handle, name.as_ptr());
                (!found.is_null()).then_some(found)
            };
            let start: Option<unsafe extern "C" fn() -> c_int> =
                find(c"nvmlInit_v2").map(|found| std::mem::transmute(found));
            if start.is_none_or(|start| start() != 0) {
                libc::dlclose(handle);
                return None;
            }
            // From here on, the end of `library` also ends NVML.
            let mut library = Self {
                handle,
                device: ptr::null_mut(),
                load: std::mem::transmute::<*mut c_void, AskLoad>(find(c"nvmlDeviceGetUtilizationRates")?),
                memory: std::mem::transmute::<*mut c_void, AskMemory>(find(c"nvmlDeviceGetMemoryInfo")?),
                temperature: find(c"nvmlDeviceGetTemperature")
                    .map(|found| std::mem::transmute::<*mut c_void, AskTemperature>(found)),
            };
            let search: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int =
                std::mem::transmute(find(c"nvmlDeviceGetHandleByPciBusId_v2")?);
            (search(address.as_ptr(), &mut library.device) == 0).then_some(library)
        }
    }

    fn look(&self) -> Option<Load> {
        // Busy with work and busy with memory, in percent. Then all bytes, the free ones and those in use.
        let (mut rates, mut bytes, mut degrees) = ([0; 2], [0; 3], 0);
        let is_known = unsafe {
            (self.load)(self.device, &mut rates) == 0 && (self.memory)(self.device, &mut bytes) == 0
        };
        let is_warm = self.temperature.is_some_and(|ask| unsafe { ask(self.device, 0, &mut degrees) == 0 });
        is_known.then(|| Load {
            busy: (f64::from(rates[0]) / 100.0).clamp(0.0, 1.0),
            memory: (bytes[2], bytes[0]),
            temperature: is_warm.then_some(f64::from(degrees)),
            sleeps: false,
        })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let end = libc::dlsym(self.handle, c"nvmlShutdown".as_ptr());
            if !end.is_null() {
                std::mem::transmute::<*mut c_void, unsafe extern "C" fn() -> c_int>(end)();
            }
            libc::dlclose(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(start: &Path, name: &str, files: &[(&str, &str)]) {
        for (file, text) in files {
            let path = start.join(name).join("device").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    #[test]
    fn cards_of_amd() {
        let start = std::env::temp_dir().join(format!("nix-manager-gpu-{}", std::process::id()));
        card(&start, "card0", &[("vendor", "0x8086\n")]);
        assert!(Card::find_in(&start).is_none());

        // A part of a processor, which borrows its memory.
        let small = [
            ("vendor", "0x1002\n"),
            ("gpu_busy_percent", "7\n"),
            ("mem_info_vram_used", "400000000\n"),
            ("mem_info_vram_total", "536870912\n"),
            ("mem_info_gtt_used", "100000000\n"),
            ("mem_info_gtt_total", "8000000000\n"),
        ];
        card(&start, "card1", &small);
        let load = Card::find_in(&start).unwrap().look().unwrap();
        assert_eq!((load.busy, load.memory), (0.07, (500_000_000, 8_536_870_912)));
        assert_eq!(load.temperature, None);

        // A real one next to it. What it could borrow does not count.
        let large = [
            ("vendor", "0x1002\n"),
            ("gpu_busy_percent", "98\n"),
            ("mem_info_vram_used", "2000000000\n"),
            ("mem_info_vram_total", "17163091968\n"),
            ("mem_info_gtt_used", "5\n"),
            ("mem_info_gtt_total", "33000000000\n"),
            ("hwmon/hwmon3/temp1_input", "61000\n"),
            ("power/runtime_status", "active\n"),
        ];
        card(&start, "card2", &large);
        let mut found = Card::find_in(&start).unwrap();
        let load = found.look().unwrap();
        assert_eq!((load.busy, load.memory), (0.98, (2_000_000_000, 17_163_091_968)));
        assert_eq!(load.temperature, Some(61.0));

        // Asleep, it is not asked.
        card(&start, "card2", &[("power/runtime_status", "suspended\n")]);
        assert_eq!(
            found.look().unwrap(),
            Load { memory: (0, 17_163_091_968), sleeps: true, ..Load::default() }
        );
        assert_eq!(Card::find_in(&start).unwrap().look().unwrap().busy, 0.07);
        fs::remove_dir_all(start).unwrap();
    }
}
