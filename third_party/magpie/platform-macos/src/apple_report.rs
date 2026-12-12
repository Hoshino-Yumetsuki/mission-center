// SPDX-License-Identifier: GPL-3.0-or-later

use crate::gpus::command_text;

// Each subscription and its previous sample are owned by a single locked device cache.
unsafe impl Send for AppleReport {}

pub(crate) struct AppleReport {
    handle: *mut libc::c_void,
    sub: *mut libc::c_void,
    channels: *mut libc::c_void,
    previous: *mut libc::c_void,
    previous_time: Option<std::time::Instant>,
    frequencies: Vec<u32>,
    efficiency_frequencies: Vec<u32>,
    cpu: bool,
    energy_observed: bool,
    sample: unsafe extern "C" fn(
        *mut libc::c_void,
        *mut libc::c_void,
        *mut libc::c_void,
    ) -> *mut libc::c_void,
    delta: unsafe extern "C" fn(
        *mut libc::c_void,
        *mut libc::c_void,
        *mut libc::c_void,
    ) -> *mut libc::c_void,
    group: unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    subgroup: unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    channel: unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    unit: unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void,
    value: unsafe extern "C" fn(*mut libc::c_void, i32) -> i64,
    count: unsafe extern "C" fn(*mut libc::c_void) -> i32,
    state: unsafe extern "C" fn(*mut libc::c_void, i32) -> *mut libc::c_void,
    residency: unsafe extern "C" fn(*mut libc::c_void, i32) -> i64,
}

pub(crate) struct AppleStats {
    pub utilization: Option<f32>,
    pub frequency_mhz: Option<u32>,
    pub power_watts: Option<f32>,
}

impl AppleReport {
    pub fn cpu() -> Option<Self> {
        Self::new(true)
    }

    pub fn gpu() -> Option<Self> {
        Self::new(false)
    }

    fn new(cpu: bool) -> Option<Self> {
        unsafe {
            let path = std::ffi::CString::new("/usr/lib/libIOReport.dylib").ok()?;
            let handle = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
            if handle.is_null() {
                return None;
            }
            macro_rules! sym {
                ($n:literal, $t:ty) => {{
                    let n = std::ffi::CString::new($n).ok()?;
                    let p = libc::dlsym(handle, n.as_ptr());
                    if p.is_null() {
                        libc::dlclose(handle);
                        return None;
                    }
                    std::mem::transmute::<*mut libc::c_void, $t>(p)
                }};
            }
            let copy = sym!(
                "IOReportCopyChannelsInGroup",
                unsafe extern "C" fn(
                    *mut libc::c_void,
                    *mut libc::c_void,
                    u64,
                    u64,
                    u64,
                ) -> *mut libc::c_void
            );
            let merge = sym!(
                "IOReportMergeChannels",
                unsafe extern "C" fn(*mut libc::c_void, *mut libc::c_void, *mut libc::c_void)
            );
            let create_sub = sym!(
                "IOReportCreateSubscription",
                unsafe extern "C" fn(
                    *mut libc::c_void,
                    *mut libc::c_void,
                    *mut *mut libc::c_void,
                    u64,
                    *mut libc::c_void,
                ) -> *mut libc::c_void
            );
            let sample = sym!(
                "IOReportCreateSamples",
                unsafe extern "C" fn(
                    *mut libc::c_void,
                    *mut libc::c_void,
                    *mut libc::c_void,
                ) -> *mut libc::c_void
            );
            let delta = sym!(
                "IOReportCreateSamplesDelta",
                unsafe extern "C" fn(
                    *mut libc::c_void,
                    *mut libc::c_void,
                    *mut libc::c_void,
                ) -> *mut libc::c_void
            );
            let group = sym!(
                "IOReportChannelGetGroup",
                unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void
            );
            let subgroup = sym!(
                "IOReportChannelGetSubGroup",
                unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void
            );
            let channel = sym!(
                "IOReportChannelGetChannelName",
                unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void
            );
            let value = sym!(
                "IOReportSimpleGetIntegerValue",
                unsafe extern "C" fn(*mut libc::c_void, i32) -> i64
            );
            let unit = sym!(
                "IOReportChannelGetUnitLabel",
                unsafe extern "C" fn(*mut libc::c_void) -> *mut libc::c_void
            );
            let count = sym!(
                "IOReportStateGetCount",
                unsafe extern "C" fn(*mut libc::c_void) -> i32
            );
            let state = sym!(
                "IOReportStateGetNameForIndex",
                unsafe extern "C" fn(*mut libc::c_void, i32) -> *mut libc::c_void
            );
            let residency = sym!(
                "IOReportStateGetResidency",
                unsafe extern "C" fn(*mut libc::c_void, i32) -> i64
            );
            let (group_name, subgroup_name) = if cpu {
                ("CPU Stats", "CPU Core Performance States")
            } else {
                ("GPU Stats", "GPU Performance States")
            };
            let cf_group = make_cf_string(group_name)?;
            let cf_subgroup = make_cf_string(subgroup_name)?;
            let channels = copy(cf_group, cf_subgroup, 0, 0, 0);
            CFRelease(cf_group);
            CFRelease(cf_subgroup);
            if channels.is_null() {
                libc::dlclose(handle);
                return None;
            }
            let energy_name = make_cf_string("Energy Model")?;
            let energy = copy(energy_name, std::ptr::null_mut(), 0, 0, 0);
            CFRelease(energy_name);
            if !energy.is_null() {
                merge(channels, energy, std::ptr::null_mut());
                CFRelease(energy);
            }
            let mut chan = std::ptr::null_mut();
            let sub = create_sub(
                std::ptr::null_mut(),
                channels,
                &mut chan,
                0,
                std::ptr::null_mut(),
            );
            CFRelease(channels);
            if sub.is_null() || chan.is_null() {
                libc::dlclose(handle);
                return None;
            }
            let (frequencies, efficiency_frequencies) = if cpu {
                let text = command_text(&["/usr/sbin/ioreg", "-r", "-n", "pmgr", "-d", "1", "-l"]);
                (cpu_frequencies(&text, 5), cpu_frequencies(&text, 1))
            } else {
                (read_gpu_frequencies(), Vec::new())
            };
            Some(Self {
                handle,
                sub,
                channels: chan,
                previous: std::ptr::null_mut(),
                previous_time: None,
                cpu,
                energy_observed: false,
                frequencies,
                efficiency_frequencies,
                sample,
                delta,
                group,
                subgroup,
                channel,
                unit,
                value,
                count,
                state,
                residency,
            })
        }
    }

    pub fn sample(&mut self) -> Option<AppleStats> {
        unsafe {
            let current = (self.sample)(self.sub, self.channels, std::ptr::null_mut());
            if current.is_null() {
                return None;
            }
            let now = std::time::Instant::now();
            let old = self.previous;
            let elapsed = self
                .previous_time
                .replace(now)
                .map(|t| now.duration_since(t).as_secs_f32());
            self.previous = current;
            if old.is_null() {
                return None;
            }
            let diff = (self.delta)(old, current, std::ptr::null_mut());
            CFRelease(old);
            if diff.is_null() {
                return None;
            }
            let key = make_cf_string("IOReportChannels")?;
            let list = CFDictionaryGetValue(diff, key);
            CFRelease(key);
            if list.is_null() {
                CFRelease(diff);
                return None;
            }
            let mut util = None;
            let mut active = 0i64;
            let mut weighted = Some(0i128);
            let mut power = None;
            let n = CFArrayGetCount(list);
            for i in 0..n {
                let item = CFArrayGetValueAtIndex(list, i) as *mut libc::c_void;
                if item.is_null() {
                    continue;
                }
                let g = cf_string((self.group)(item));
                let sg = cf_string((self.subgroup)(item));
                let ch = cf_string((self.channel)(item));
                let gpu = g == "GPU Stats" && sg == "GPU Performance States" && ch == "GPUPH";
                let cpu = g == "CPU Stats" && sg == "CPU Core Performance States";
                if gpu || cpu {
                    let table = if cpu && ch.starts_with("ECPU") {
                        &self.efficiency_frequencies
                    } else if gpu || ch.starts_with("PCPU") {
                        &self.frequencies
                    } else {
                        continue;
                    };
                    let mut total = 0;
                    let mut busy = 0;
                    let mut index = 0;
                    for s in 0..(self.count)(item) {
                        let ticks = (self.residency)(item, s);
                        let name = cf_string((self.state)(item, s));
                        if ticks < 0 || name.is_empty() {
                            weighted = None;
                            total = 0;
                            break;
                        }
                        total += ticks;
                        if matches!(name.as_str(), "IDLE" | "OFF" | "DOWN") {
                            continue;
                        }
                        busy += ticks;
                        // IOReport can expose unused trailing P-states beyond the DVFS table.
                        if ticks > 0 {
                            weighted = weighted
                                .zip(table.get(index))
                                .map(|(sum, mhz)| sum + i128::from(ticks) * i128::from(*mhz));
                        }
                        index += 1;
                    }
                    if gpu && total > 0 {
                        util = Some(busy as f32 * 100.0 / total as f32);
                    }
                    active += busy;
                }
                let energy = if self.cpu { "CPU Energy" } else { "GPU Energy" };
                if g == "Energy Model" && ch == energy {
                    let value = (self.value)(item, 0);
                    // Some SoCs publish a CPU Energy channel that never counts.
                    self.energy_observed |= value > 0;
                    if value >= 0 && (!self.cpu || self.energy_observed) {
                        if let Some(seconds) = elapsed.filter(|s| *s > 0.0) {
                            let unit = cf_string((self.unit)(item));
                            power = energy_joules(value, &unit).map(|joules| joules / seconds);
                        }
                    }
                }
            }
            CFRelease(diff);
            let freq = weighted
                .filter(|_| active > 0)
                .map(|sum| (sum / i128::from(active)) as u32);
            if util.is_none() && freq.is_none() && power.is_none() {
                None
            } else {
                Some(AppleStats {
                    utilization: util,
                    frequency_mhz: freq,
                    power_watts: power,
                })
            }
        }
    }
}

impl Drop for AppleReport {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                CFRelease(self.previous);
            }
            if !self.sub.is_null() {
                CFRelease(self.sub);
            }
            if !self.channels.is_null() {
                CFRelease(self.channels);
            }
            if !self.handle.is_null() {
                libc::dlclose(self.handle);
            }
        }
    }
}

pub(crate) fn energy_joules(value: i64, unit: &str) -> Option<f32> {
    match unit {
        "nJ" => Some(value as f32 / 1e9),
        "uJ" | "µJ" => Some(value as f32 / 1e6),
        "mJ" => Some(value as f32 / 1e3),
        "J" => Some(value as f32),
        _ => None,
    }
}

fn read_gpu_frequencies() -> Vec<u32> {
    let text = command_text(&[
        "/usr/sbin/ioreg",
        "-p",
        "IODeviceTree",
        "-r",
        "-n",
        "sgx",
        "-l",
    ]);
    parse_gpu_frequencies(&text)
}

pub(crate) fn parse_gpu_frequencies(text: &str) -> Vec<u32> {
    frequencies(text, "perf-states", 1_000_000)
}

fn cpu_frequencies(text: &str, cluster: u8) -> Vec<u32> {
    let key = format!("voltage-states{cluster}");
    // Newer pmgr tables encode periods in the main property and kHz in -sram.
    for property in [format!("{key}-sram"), key] {
        for divisor in [1_000_000, 1000] {
            let table = frequencies(text, &property, divisor);
            if !table.is_empty()
                && table.is_sorted()
                && table.iter().all(|f| (100..=10000).contains(f))
            {
                return table;
            }
        }
    }
    Vec::new()
}

fn frequencies(text: &str, key: &str, divisor: u32) -> Vec<u32> {
    let Some((_, data)) = text.split_once(&format!("\"{key}\" = <")) else {
        return Vec::new();
    };
    let Some((hex, _)) = data.split_once('>') else {
        return Vec::new();
    };
    if hex.len() % 16 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Vec::new();
    }
    let mut table = Vec::new();
    for offset in (0..hex.len()).step_by(16) {
        let Ok(raw) = u32::from_str_radix(&hex[offset..offset + 8], 16) else {
            return Vec::new();
        };
        let raw = raw.swap_bytes();
        if raw == 0 && table.is_empty() {
            continue;
        }
        if raw / divisor == 0 {
            return Vec::new();
        }
        table.push(raw / divisor);
    }
    table
}

unsafe fn cf_string(value: *const libc::c_void) -> String {
    if value.is_null() {
        return String::new();
    }
    let mut buf = [0i8; 128];
    if CFStringGetCString(
        value,
        buf.as_mut_ptr(),
        buf.len() as libc::c_long,
        0x08000100,
    ) {
        std::ffi::CStr::from_ptr(buf.as_ptr())
            .to_string_lossy()
            .into_owned()
    } else {
        String::new()
    }
}
unsafe fn make_cf_string(value: &str) -> Option<*mut libc::c_void> {
    let value = std::ffi::CString::new(value).ok()?;
    let result = CFStringCreateWithCString(std::ptr::null_mut(), value.as_ptr(), 0x08000100);
    (!result.is_null()).then_some(result)
}

extern "C" {
    fn CFStringCreateWithCString(
        a: *const libc::c_void,
        b: *const libc::c_char,
        e: u32,
    ) -> *mut libc::c_void;
    fn CFStringGetCString(
        a: *const libc::c_void,
        b: *mut libc::c_char,
        l: libc::c_long,
        e: u32,
    ) -> bool;
    fn CFRelease(a: *const libc::c_void);
    fn CFDictionaryGetValue(a: *const libc::c_void, k: *const libc::c_void) -> *const libc::c_void;
    fn CFArrayGetCount(a: *const libc::c_void) -> libc::c_long;
    fn CFArrayGetValueAtIndex(a: *const libc::c_void, i: libc::c_long) -> *const libc::c_void;
}

#[test]
fn decodes_cluster_frequencies() {
    let pmgr = r#""voltage-states1-sram" = <e0d40e00160300000094110016030000>
                  "voltage-states5" = <00ca9a3b00000000>"#;
    assert_eq!(cpu_frequencies(pmgr, 1), [972, 1152]);
    assert_eq!(cpu_frequencies(pmgr, 5), [1000]);
    assert!(cpu_frequencies(pmgr, 2).is_empty());
    assert!(parse_gpu_frequencies(r#""perf-states" = <8078251458020000ff>"#).is_empty());
}
