/* src/gpus.rs
 *
 * Copyright 2025 Mission Center Developers
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program.  If not, see <http://www.gnu.org/licenses/>.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

use std::collections::HashMap;
use std::process::Command;

use magpie_platform::gpus::{ApiVersion, Gpu};

#[cfg(target_arch = "aarch64")]
use crate::apple_report::AppleReport;

pub struct GpuCache {
    gpus: HashMap<String, Gpu>,
    static_loaded: bool,
    unavailable: HashMap<String, Gpu>,
    #[cfg(target_arch = "aarch64")]
    apple_report: Option<AppleReport>,
}

impl magpie_platform::gpus::GpuCache for GpuCache {
    fn new() -> Self {
        Self {
            gpus: HashMap::new(),
            static_loaded: false,
            unavailable: HashMap::new(),
            #[cfg(target_arch = "aarch64")]
            apple_report: None,
        }
    }

    fn refresh(&mut self) {
        if !self.static_loaded {
            self.gpus = enumerate_static_gpus();
            self.static_loaded = !self.gpus.is_empty();
            #[cfg(target_arch = "aarch64")]
            {
                self.apple_report = AppleReport::gpu();
            }
        }
        self.gpus.extend(self.unavailable.drain());
        refresh_dynamic(
            &mut self.gpus,
            #[cfg(target_arch = "aarch64")]
            self.apple_report.as_mut(),
        );
        // Keep the inventory for retries, but do not publish empty device pages.
        self.unavailable.extend(self.gpus.extract_if(|_, gpu| {
            gpu.utilization_percent.is_none()
                && gpu.used_memory.is_none()
                && gpu.used_shared_memory.is_none()
                && gpu.power_draw_watts.is_none()
                && gpu.clock_speed_mhz.is_none()
                && gpu.temperature_c.is_none()
        }));
    }

    fn cached_entries(&self) -> &HashMap<String, Gpu> {
        &self.gpus
    }
}

fn enumerate_static_gpus() -> HashMap<String, Gpu> {
    let text = command_text(&["/usr/sbin/system_profiler", "SPDisplaysDataType"]);

    let mut gpus = HashMap::new();
    let mut idx = 0u32;
    let mut name: Option<String> = None;
    let mut vendor_id = 0u32;
    let mut device_id = 0u32;
    let mut metal: Option<ApiVersion> = None;
    let mut total_memory = None;

    let flush = |gpus: &mut HashMap<String, Gpu>,
                 idx: &mut u32,
                 name: &mut Option<String>,
                 vendor_id: &mut u32,
                 device_id: &mut u32,
                 metal: &mut Option<ApiVersion>,
                 total_memory: &mut Option<u64>| {
        let Some(device_name) = name.take() else {
            return;
        };
        let id = format!("gpu-{idx}");
        *idx += 1;
        gpus.insert(
            id.clone(),
            Gpu {
                id,
                device_name: Some(device_name),
                vendor_id: *vendor_id,
                device_id: *device_id,
                total_memory: *total_memory,
                metal_version: metal.take(),
                encode_decode_shared: true,
                ..Default::default()
            },
        );
        *vendor_id = 0;
        *device_id = 0;
        *total_memory = None;
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "Graphics/Displays:" {
            continue;
        }

        let indent = line.len() - line.trim_start().len();
        // GPU sections are indent-4 headings that are not property lines.
        if indent == 4 && trimmed.ends_with(':') && !is_display_property(trimmed) {
            flush(
                &mut gpus,
                &mut idx,
                &mut name,
                &mut vendor_id,
                &mut device_id,
                &mut metal,
                &mut total_memory,
            );
            name = Some(trimmed.trim_end_matches(':').to_string());
            continue;
        }

        if let Some(v) = field(trimmed, "Chipset Model") {
            name = Some(v);
        } else if let Some(v) = field(trimmed, "Vendor") {
            vendor_id = parse_vendor_id(&v);
        } else if let Some(v) = field(trimmed, "Device ID") {
            device_id = parse_hex_u32(&v).unwrap_or(0);
        } else if let Some(v) = field(trimmed, "Metal Support") {
            metal = parse_metal_version(&v);
        } else if let Some(v) = field(trimmed, "VRAM (Total)").or_else(|| field(trimmed, "VRAM")) {
            total_memory = parse_vram(&v);
        }
    }

    flush(
        &mut gpus,
        &mut idx,
        &mut name,
        &mut vendor_id,
        &mut device_id,
        &mut metal,
        &mut total_memory,
    );

    gpus
}

fn refresh_dynamic(
    gpus: &mut HashMap<String, Gpu>,
    #[cfg(target_arch = "aarch64")] report: Option<&mut AppleReport>,
) {
    // Values are optional samples: clear them before every refresh so a real zero
    // and an unavailable sensor cannot leave a previous value looking current.
    for gpu in gpus.values_mut() {
        gpu.utilization_percent = None;
        gpu.power_draw_watts = None;
        gpu.clock_speed_mhz = None;
        gpu.temperature_c = None;
        gpu.used_memory = None;
        gpu.used_shared_memory = None;
        gpu.total_shared_memory = None;
    }

    // IOAccelerator output is not correlated with system_profiler GPU IDs.
    // Only associate it when there is exactly one GPU.
    if gpus.len() != 1 {
        return;
    }
    let gpu = gpus.values_mut().next().unwrap();
    let stats = read_ioaccelerator_stats();
    gpu.utilization_percent = stats.util_percent;
    if gpu.vendor_id == 0x106b {
        gpu.used_shared_memory = stats.used_memory;
    }

    #[cfg(target_arch = "aarch64")]
    if gpu.vendor_id == 0x106b {
        gpu.temperature_c = crate::sensors::gpu_temperature();
        if let Some(stats) = report.and_then(|report| report.sample()) {
            gpu.utilization_percent = stats.utilization.or(gpu.utilization_percent);
            gpu.power_draw_watts = stats.power_watts;
            gpu.clock_speed_mhz = stats.frequency_mhz;
        }
    }
}

struct AcceleratorStats {
    util_percent: Option<f32>,
    used_memory: Option<u64>,
}

fn read_ioaccelerator_stats() -> AcceleratorStats {
    let text = command_text(&["/usr/sbin/ioreg", "-r", "-d", "1", "-c", "IOAccelerator"]);
    parse_accelerator_stats(&text)
}

fn parse_accelerator_stats(text: &str) -> AcceleratorStats {
    if text
        .lines()
        .filter(|line| line.trim_start().starts_with("+-o "))
        .count()
        != 1
    {
        return AcceleratorStats {
            util_percent: None,
            used_memory: None,
        };
    }
    let util_percent = extract_ioreg_u64(text, "Device Utilization %")
        .filter(|value| *value <= 100)
        .map(|value| value as f32);
    let used_memory = extract_ioreg_u64(text, "In use system memory");

    AcceleratorStats {
        util_percent,
        used_memory,
    }
}

fn is_display_property(trimmed: &str) -> bool {
    [
        "Chipset Model:",
        "Type:",
        "Bus:",
        "Vendor:",
        "Metal Support:",
        "Total Number of Cores:",
        "Displays:",
        "VRAM",
        "PCIe",
        "Device ID:",
    ]
    .iter()
    .any(|p| trimmed.starts_with(p))
}

fn field(line: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    line.strip_prefix(&prefix)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(crate) fn command_text(cmd: &[&str]) -> String {
    let (bin, args) = match cmd.split_first() {
        Some(v) => v,
        None => return String::new(),
    };
    Command::new(bin)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn extract_ioreg_u64(text: &str, key: &str) -> Option<u64> {
    let search = format!("\"{key}\"=");
    let pos = text.find(&search)?;
    let rest = &text[pos + search.len()..];
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num.parse().ok()
}

fn parse_vendor_id(s: &str) -> u32 {
    if let Some(hex) = s
        .split('(')
        .nth(1)
        .and_then(|x| x.strip_suffix(')'))
        .and_then(|x| x.trim().strip_prefix("0x"))
    {
        if let Ok(id) = u32::from_str_radix(hex, 16) {
            return id;
        }
    }
    let lower = s.to_lowercase();
    if lower.contains("apple") {
        0x106b
    } else if lower.contains("amd") || lower.contains("ati") {
        0x1002
    } else if lower.contains("nvidia") {
        0x10de
    } else if lower.contains("intel") {
        0x8086
    } else {
        0
    }
}

fn parse_hex_u32(s: &str) -> Option<u32> {
    let s = s.trim().strip_prefix("0x").unwrap_or(s.trim());
    u32::from_str_radix(s, 16).ok()
}

fn parse_metal_version(s: &str) -> Option<ApiVersion> {
    let lower = s.to_lowercase();
    let major = lower
        .split("metal ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse::<u32>()
        .ok()?;
    Some(ApiVersion {
        major,
        minor: 0,
        patch: None,
    })
}

fn parse_vram(s: &str) -> Option<u64> {
    let lower = s.to_lowercase();
    let num: f64 = lower
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .parse()
        .ok()?;
    if lower.contains("gb") {
        Some((num * 1024.0 * 1024.0 * 1024.0) as u64)
    } else if lower.contains("mb") {
        Some((num * 1024.0 * 1024.0) as u64)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerator_samples_preserve_zero_and_unavailable() {
        let stats = parse_accelerator_stats("+-o GPU\n{\"Device Utilization %\"=0,\"In use system memory\"=0,\"Alloc system memory\"=123}");
        assert_eq!(stats.util_percent, Some(0.0));
        assert_eq!(stats.used_memory, Some(0));
        let stats = parse_accelerator_stats(
            "+-o GPU\n{\"Device Utilization %\"=101,\"Alloc system memory\"=123}",
        );
        assert_eq!(stats.util_percent, None);
        assert_eq!(stats.used_memory, None);
        let stats = parse_accelerator_stats("+-o GPU 1\n{\"Device Utilization %\"=30}\n+-o GPU 2");
        assert_eq!(stats.util_percent, None);
        assert_eq!(stats.used_memory, None);
        assert!(parse_metal_version("Supported, Metal GPUFamily Apple 9").is_none());
        assert_eq!(parse_metal_version("Metal 4").unwrap().major, 4);
        #[cfg(target_arch = "aarch64")]
        {
            use crate::apple_report::{energy_joules, parse_gpu_frequencies};
            assert_eq!(energy_joules(1_000_000_000, "nJ"), Some(1.0));
            assert_eq!(energy_joules(1_000_000, "µJ"), Some(1.0));
            assert_eq!(energy_joules(1_000, "mJ"), Some(1.0));
            assert_eq!(energy_joules(1, "J"), Some(1.0));
            assert_eq!(energy_joules(1, "unknown"), None);
            assert_eq!(
                parse_gpu_frequencies("\"perf-states\" = <000000007d0000008078251458020000>"),
                vec![338]
            );
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    #[ignore = "samples native GPU counters"]
    fn native_gpu_sample() {
        let mut cache = <GpuCache as magpie_platform::gpus::GpuCache>::new();
        magpie_platform::gpus::GpuCache::refresh(&mut cache);
        eprintln!(
            "IOReport subscription available: {}",
            cache.apple_report.is_some()
        );
        std::thread::sleep(std::time::Duration::from_secs(1));
        magpie_platform::gpus::GpuCache::refresh(&mut cache);
        for gpu in cache.gpus.values() {
            eprintln!("GPU {:?}: utilization {:?}%, power {:?} W, clock {:?} MHz, temperature {:?} °C, shared usage {:?} bytes", gpu.device_name, gpu.utilization_percent, gpu.power_draw_watts, gpu.clock_speed_mhz, gpu.temperature_c, gpu.used_shared_memory);
        }
    }
}
