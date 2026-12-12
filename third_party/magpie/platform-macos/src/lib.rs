/* src/lib.rs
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

mod about;
#[cfg(target_arch = "aarch64")]
mod apple_report;
mod apps;
mod battery;
mod cpu;
mod disks;
mod fan;
#[cfg(target_arch = "aarch64")]
mod sensors;
mod gpus;
mod memory;
mod network;
mod processes;
mod services;
mod util;

mod setup_script;

pub struct DataCacheTypes;

impl magpie_platform::DataCacheTypes for DataCacheTypes {
    type AboutCache = about::AboutCache;
    type AppCache = apps::AppCache;
    type BatteryCache = battery::BatteryCache;
    type CpuCache = cpu::CpuCache;
    type DisksCache = disks::DisksCache;
    type DisksManager = disks::DisksManager;
    type FanCache = fan::FanCache;
    type GpuCache = gpus::GpuCache;
    type MemoryCache = memory::MemoryCache;
    type NetworkCache = network::NetworkCache;
    type NpuCache = NpuCache;
    type ProcessCache = processes::ProcessCache;
    type ProcessManager = processes::ProcessManager;
    type ServiceCache = services::ServiceCache;
    type ServicesManager = services::ServiceManager;
    type SetupScript = setup_script::SetupScript;
}

// macOS does not expose per-device Neural Engine utilization.
pub struct NpuCache;

impl magpie_platform::npus::NpuCache for NpuCache {
    fn new() -> Self {
        Self
    }
    fn refresh(&mut self) {}
    fn cached_entries(&self) -> &[magpie_platform::npus::Npu] {
        &[]
    }
}
