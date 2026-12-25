//! The part of NVML that is needed here. This library comes with the driver of NVIDIA, and `nvml.h` describes it.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_uint, c_ulonglong, c_void},
    ptr,
};

use super::gpu::{Details, Fan, Limits, Load};

pub struct Library {
    handle: *mut c_void,
    device: *mut c_void,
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

    /// Only opens the file. No card notices that.
    pub fn is_there() -> bool {
        Self::load().is_some_and(|handle| unsafe { libc::dlclose(handle) == 0 })
    }

    /// `address` is where the card is, like "0000:01:00.0". This wakes it up.
    pub fn open(address: &str) -> Option<Self> {
        let address = CString::new(address).ok()?;
        let handle = Self::load()?;
        // Safety: the types are those of `nvml.h`, and the pointers live longer than the calls.
        unsafe {
            let start = libc::dlsym(handle, c"nvmlInit_v2".as_ptr());
            if start.is_null() || std::mem::transmute::<*mut c_void, extern "C" fn() -> c_int>(start)() != 0 {
                libc::dlclose(handle);
                return None;
            }
            // From here on, the end of `library` also ends NVML.
            let mut library = Self { handle, device: ptr::null_mut() };
            let search = library.find(c"nvmlDeviceGetHandleByPciBusId_v2")?;
            let search: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int =
                std::mem::transmute(search);
            (search(address.as_ptr(), &mut library.device) == 0).then_some(library)
        }
    }

    fn find(&self, name: &CStr) -> Option<*mut c_void> {
        let found = unsafe { libc::dlsym(self.handle, name.as_ptr()) };
        (!found.is_null()).then_some(found)
    }

    /// Asks a question whose answer is written to one place. What the driver does not know or the card does not have is
    /// no answer.
    fn ask<T: Default>(&self, question: &CStr) -> Option<T> {
        let mut answer = T::default();
        // Safety: everybody who calls this names the type that `nvml.h` has for the answer.
        unsafe {
            let ask: unsafe extern "C" fn(*mut c_void, *mut T) -> c_int =
                std::mem::transmute(self.find(question)?);
            (ask(self.device, &mut answer) == 0).then_some(answer)
        }
    }

    /// The same for questions about one of several parts.
    fn ask_about(&self, question: &CStr, part: c_int) -> Option<f64> {
        let mut answer: c_uint = 0;
        // Safety: as above. All questions that are asked this way have a number for an answer.
        unsafe {
            let ask: unsafe extern "C" fn(*mut c_void, c_int, *mut c_uint) -> c_int =
                std::mem::transmute(self.find(question)?);
            (ask(self.device, part, &mut answer) == 0).then_some(f64::from(answer))
        }
    }

    /// How busy it is with work, and how busy with its memory.
    fn rates(&self) -> Option<[f64; 2]> {
        let rates: [c_uint; 2] = self.ask(c"nvmlDeviceGetUtilizationRates")?;
        Some(rates.map(|percent| (f64::from(percent) / 100.0).clamp(0.0, 1.0)))
    }

    pub fn busy(&self) -> Option<f64> {
        self.rates().map(|[work, _]| work)
    }

    /// How busy the parts for films are. One plays them, the other one records.
    fn video(&self) -> Option<f64> {
        let of = |question: &CStr| {
            let (mut percent, mut time): (c_uint, c_uint) = (0, 0);
            // Safety: as above. The second answer is how long the driver looked.
            unsafe {
                let ask: unsafe extern "C" fn(*mut c_void, *mut c_uint, *mut c_uint) -> c_int =
                    std::mem::transmute(self.find(question)?);
                (ask(self.device, &mut percent, &mut time) == 0).then_some(f64::from(percent) / 100.0)
            }
        };
        let both = [of(c"nvmlDeviceGetDecoderUtilization"), of(c"nvmlDeviceGetEncoderUtilization")];
        both.into_iter().flatten().reduce(f64::max)
    }

    pub fn look(&self) -> Option<Load> {
        // All bytes, the free ones and those in use.
        let bytes: [c_ulonglong; 3] = self.ask(c"nvmlDeviceGetMemoryInfo")?;
        Some(Load {
            busy: self.busy()?,
            memory: (bytes[2], bytes[0]),
            temperature: self.ask_about(c"nvmlDeviceGetTemperature", 0),
            sleeps: false,
        })
    }

    pub fn details(&self) -> Details {
        let number = |question: &CStr| self.ask::<c_uint>(question).map(f64::from);
        let clock = |part: c_int| self.ask_about(c"nvmlDeviceGetClockInfo", part).map(|mega| mega * 1e6);
        Details {
            clock: clock(0),
            memory_clock: clock(2),
            memory_busy: self.rates().map(|[_, memory]| memory),
            video: self.video(),
            // Both count in thousandths.
            power: number(c"nvmlDeviceGetPowerUsage").map(|milli| milli / 1000.0),
            power_limit: number(c"nvmlDeviceGetEnforcedPowerLimit").map(|milli| milli / 1000.0),
            fan: number(c"nvmlDeviceGetFanSpeed").map(|percent| Fan::Part(percent / 100.0)),
            is_slowed: self
                .ask::<c_ulonglong>(c"nvmlDeviceGetCurrentClocksThrottleReasons")
                .is_some_and(is_slowed),
            ..Details::default()
        }
    }

    pub fn limits(&self) -> Limits {
        Limits {
            clock: self.ask_about(c"nvmlDeviceGetMaxClockInfo", 0).map(|mega| mega * 1e6),
            // The heat at which it gets slower. At the other one it switches itself off.
            edge: self.ask_about(c"nvmlDeviceGetTemperatureThreshold", 1),
            ..Limits::default()
        }
    }
}

/// Two of the reasons to be slow are heat. The others are power, and choices such as a fixed speed.
fn is_slowed(reasons: u64) -> bool {
    reasons & (0x20 | 0x40) != 0
}

impl Drop for Library {
    fn drop(&mut self) {
        // Safety: nothing of the library is used after this.
        unsafe {
            if let Some(end) = self.find(c"nvmlShutdown") {
                std::mem::transmute::<*mut c_void, extern "C" fn() -> c_int>(end)();
            }
            libc::dlclose(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_heat_is_a_bad_reason_to_be_slow() {
        assert_eq!([0x01, 0x04, 0x08 | 0x40].map(is_slowed), [false, false, true]);
    }
}
