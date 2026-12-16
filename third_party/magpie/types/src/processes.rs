/* src/processes.proto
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

include!(concat!(env!("OUT_DIR"), "/magpie.processes.rs"));

impl ProcessUsageStats {
    pub fn merge(&mut self, other: &Self) {
        // Missing counters are independent. Keep a known total if one child
        // has no baseline (or no permission), and NaN if none are readable.
        fn sum_known(a: f32, b: f32) -> f32 {
            match (a.is_finite(), b.is_finite()) {
                (true, true) => a + b,
                (true, false) => a,
                _ => b,
            }
        }
        self.cpu_usage = sum_known(self.cpu_usage, other.cpu_usage);
        self.memory_usage += other.memory_usage;
        self.swap_usage += other.swap_usage;
        self.disk_usage = sum_known(self.disk_usage, other.disk_usage);
        self.network_usage += other.network_usage;
        self.gpu_usage += other.gpu_usage;
        self.gpu_memory_usage += other.gpu_memory_usage;
    }
}

impl AsRef<Process> for Process {
    fn as_ref(&self) -> &Process {
        self
    }
}

impl AsMut<Process> for Process {
    fn as_mut(&mut self) -> &mut Process {
        self
    }
}

impl Process {
    pub fn merged_usage_stats(&self, processes: &HashMap<u32, Process>) -> ProcessUsageStats {
        let mut usage_stats = self.usage_stats.clone();
        for child_pid in &self.children {
            if let Some(child) = processes.get(child_pid) {
                let child_usage_stats = child.merged_usage_stats(processes);
                usage_stats.merge(&child_usage_stats);
            }
        }
        usage_stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_counters_do_not_erase_other_processes() {
        let mut parent = Process::default();
        parent.children.push(2);
        parent.usage_stats.cpu_usage = 4.0;
        parent.usage_stats.disk_usage = f32::NAN;
        let mut child = Process::default();
        child.usage_stats.cpu_usage = f32::NAN;
        child.usage_stats.disk_usage = 500.0;
        let stats = parent.merged_usage_stats(&HashMap::from([(2, child)]));
        assert_eq!((stats.cpu_usage, stats.disk_usage), (4.0, 500.0));
        assert!(parent
            .merged_usage_stats(&HashMap::new())
            .disk_usage
            .is_nan());
    }
}
