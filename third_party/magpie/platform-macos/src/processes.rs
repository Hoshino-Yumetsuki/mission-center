/* src/processes.rs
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
use std::time::Instant;

use mach2::mach_time::mach_absolute_time;

use magpie_platform::processes::{NetworkStatsError, Process, ProcessState, ProcessUsageStats};

#[derive(Debug, PartialEq)]
enum ProcessStart {
    Native(u64, u64), // seconds and microseconds
    Ps(String),       // lstart in the C locale
}

#[derive(Debug)]
struct RawStats {
    start: ProcessStart,
    cpu_ticks: u64,
    disk_bytes: Option<(u64, u64)>,
    timestamp: Instant,
    mach_time: u64,
}

impl RawStats {
    fn rates(&self, previous: Option<&Self>) -> (f32, f32) {
        let Some(prev) = previous.filter(|p| p.start == self.start) else {
            return (f32::NAN, f32::NAN);
        };
        let seconds = self.timestamp.duration_since(prev.timestamp).as_secs_f64();
        if seconds <= 0.0 {
            return (f32::NAN, f32::NAN);
        }
        let cpu = self
            .cpu_ticks
            .checked_sub(prev.cpu_ticks)
            .and_then(|delta| {
                match self.start {
                    // PROC_PIDTASKALLINFO and mach_absolute_time use the same timebase.
                    ProcessStart::Native(..) => {
                        let elapsed = self
                            .mach_time
                            .checked_sub(prev.mach_time)
                            .filter(|&n| n > 0)?;
                        Some(delta as f64 * 100.0 / elapsed as f64)
                    }
                    // ps reports cumulative CPU time in hundredths of a second.
                    ProcessStart::Ps(_) => Some(delta as f64 / seconds),
                }
            });
        let disk = self
            .disk_bytes
            .zip(prev.disk_bytes)
            .and_then(|((r, w), (r0, w0))| {
                Some((r.checked_sub(r0)? as f64 + w.checked_sub(w0)? as f64) / seconds)
            });
        (
            cpu.unwrap_or(f64::NAN) as f32,
            disk.unwrap_or(f64::NAN) as f32,
        )
    }
}

pub struct ProcessCache {
    processes: HashMap<u32, Process>,
    raw_stats: HashMap<u32, RawStats>,
    network_stats_error: Option<NetworkStatsError>,
}

impl magpie_platform::processes::ProcessCache for ProcessCache {
    fn new() -> Self {
        Self {
            processes: HashMap::new(),
            raw_stats: HashMap::new(),
            network_stats_error: None,
        }
    }

    fn refresh(&mut self) {
        let now = Instant::now();
        let mach_time = unsafe { mach_absolute_time() };
        let pids = list_pids();

        let mut new_map: HashMap<u32, Process> = HashMap::with_capacity(pids.len());
        let mut new_stats: HashMap<u32, RawStats> = HashMap::with_capacity(pids.len());
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();

        let mut unavailable = Vec::new();
        for pid in pids {
            let Some(info) = read_proc_task_info(pid) else {
                unavailable.push(pid);
                continue;
            };
            let stats = RawStats {
                start: info.start,
                cpu_ticks: info.cpu_ticks,
                disk_bytes: info.disk_bytes,
                timestamp: now,
                mach_time,
            };
            new_map.insert(
                pid,
                Process {
                    pid,
                    parent: info.parent,
                    name: read_proc_name(pid),
                    cmd: read_proc_cmdline(pid),
                    exe: read_proc_exe(pid),
                    state: info.state as i32,
                    task_count: info.thread_count as u64,
                    usage_stats: ProcessUsageStats {
                        memory_usage: info.resident_bytes,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            );
            new_stats.insert(pid, stats);
        }

        // libproc often denies access to other users' tasks, including launchd.
        // Only fill missing PIDs from this snapshot, not the ps subprocess itself.
        if !unavailable.is_empty() {
            let mut fallback = ps_snapshot();
            for pid in unavailable {
                if let Some((process, stats)) = fallback.remove(&pid) {
                    new_map.insert(pid, process);
                    new_stats.insert(pid, stats);
                }
            }
        }
        for (&pid, process) in &mut new_map {
            let (cpu, disk) = new_stats[&pid].rates(self.raw_stats.get(&pid));
            process.usage_stats.cpu_usage = cpu;
            process.usage_stats.disk_usage = disk;
            if process.parent != pid {
                children.entry(process.parent).or_default().push(pid);
            }
        }

        children.remove(&0);
        for (parent, kids) in children {
            if let Some(parent) = new_map.get_mut(&parent) {
                parent.children = kids;
            }
        }

        self.processes = new_map;
        self.raw_stats = new_stats;
    }

    fn cached_entries(&self) -> &HashMap<u32, Process> {
        &self.processes
    }

    fn cached_network_stats_error(&self) -> &Option<NetworkStatsError> {
        &self.network_stats_error
    }
}

pub struct ProcessManager;

impl magpie_platform::processes::ProcessManager for ProcessManager {
    fn new() -> Self {
        Self
    }

    fn terminate_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGTERM);
    }

    fn kill_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGKILL);
    }

    fn interrupt_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGINT);
    }

    fn signal_user_one_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGUSR1);
    }

    fn signal_user_two_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGUSR2);
    }

    fn hangup_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGHUP);
    }

    fn continue_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGCONT);
    }

    fn suspend_processes(&self, pids: Vec<u32>) {
        send_signals(&pids, libc::SIGSTOP);
    }
}

fn send_signals(pids: &[u32], signal: libc::c_int) {
    for pid in pids {
        let rc = unsafe { libc::kill(*pid as libc::pid_t, signal) };
        if rc != 0 {
            log::debug!(
                "kill({}, {}) failed: {}",
                pid,
                signal,
                std::io::Error::last_os_error()
            );
        }
    }
}

struct ProcTaskInfo {
    start: ProcessStart,
    parent: u32,
    state: ProcessState,
    cpu_ticks: u64,
    resident_bytes: u64,
    disk_bytes: Option<(u64, u64)>,
    thread_count: u32,
}

fn list_pids() -> Vec<u32> {
    unsafe {
        let count = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if count <= 0 {
            return vec![];
        }
        let mut buf: Vec<libc::pid_t> = vec![0; count as usize + 64];
        let actual = libc::proc_listallpids(
            buf.as_mut_ptr() as *mut libc::c_void,
            (buf.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int,
        );
        if actual <= 0 {
            return vec![];
        }
        buf[..actual as usize]
            .iter()
            .filter(|&&p| p > 0)
            .map(|&p| p as u32)
            .collect()
    }
}

fn read_proc_task_info(pid: u32) -> Option<ProcTaskInfo> {
    unsafe {
        let mut task: libc::proc_taskallinfo = std::mem::zeroed();
        let ret = libc::proc_pidinfo(
            pid as libc::pid_t,
            libc::PROC_PIDTASKALLINFO,
            0,
            &mut task as *mut libc::proc_taskallinfo as *mut libc::c_void,
            std::mem::size_of::<libc::proc_taskallinfo>() as libc::c_int,
        );
        if ret as usize != std::mem::size_of::<libc::proc_taskallinfo>() {
            return None;
        }
        let info = task.ptinfo;
        let bsd = task.pbsd;

        let mut disk_info: libc::rusage_info_v2 = std::mem::zeroed();
        let disk_ret = libc::proc_pid_rusage(
            pid as libc::pid_t,
            libc::RUSAGE_INFO_V2,
            &mut disk_info as *mut libc::rusage_info_v2 as *mut libc::rusage_info_t,
        );
        Some(ProcTaskInfo {
            start: ProcessStart::Native(bsd.pbi_start_tvsec, bsd.pbi_start_tvusec),
            parent: bsd.pbi_ppid,
            state: map_proc_state(bsd.pbi_status),
            cpu_ticks: info.pti_total_user.saturating_add(info.pti_total_system),
            resident_bytes: info.pti_resident_size,
            disk_bytes: (disk_ret == 0).then_some((
                disk_info.ri_diskio_bytesread,
                disk_info.ri_diskio_byteswritten,
            )),
            thread_count: info.pti_threadnum as u32,
        })
    }
}

fn read_proc_name(pid: u32) -> String {
    unsafe {
        let mut buf = [0u8; 1024];
        let ret = libc::proc_name(
            pid as libc::pid_t,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len() as u32,
        );
        if ret <= 0 {
            return format!("pid:{}", pid);
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(ret as usize);
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

fn read_proc_exe(pid: u32) -> String {
    unsafe {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let ret = libc::proc_pidpath(
            pid as libc::pid_t,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len() as u32,
        );
        if ret <= 0 {
            return String::new();
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(ret as usize);
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

fn read_proc_cmdline(pid: u32) -> Vec<String> {
    unsafe {
        let mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        let mut size: libc::size_t = 0;
        if libc::sysctl(
            mib.as_ptr() as *mut libc::c_int,
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return vec![];
        }
        let mut buf: Vec<u8> = vec![0u8; size];
        if libc::sysctl(
            mib.as_ptr() as *mut libc::c_int,
            3,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return vec![];
        }
        parse_proc_cmdline(&buf[..size])
    }
}

fn parse_proc_cmdline(buf: &[u8]) -> Vec<String> {
    let Some(header) = buf.get(..4) else {
        return vec![];
    };
    let argc = i32::from_ne_bytes(header.try_into().unwrap()).max(0) as usize;
    let rest = &buf[4..];
    let Some(exe_end) = rest.iter().position(|&b| b == 0) else {
        return vec![];
    };
    let args_start = rest[exe_end..]
        .iter()
        .position(|&b| b != 0)
        .map(|p| exe_end + p)
        .unwrap_or(rest.len());

    if args_start == rest.len() {
        return vec![];
    }
    rest[args_start..]
        .split(|&b| b == 0)
        .take(argc)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

fn ps_snapshot() -> HashMap<u32, (Process, RawStats)> {
    let now = Instant::now();
    let output = Command::new("/bin/ps")
        .env("LC_ALL", "C")
        .args(["-Aww", "-o", "pid=,ppid=,state=,time=,rss=,lstart=,comm="])
        .output();
    let Some(out) = output.ok().filter(|o| o.status.success()) else {
        return HashMap::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| parse_ps_row(line, now))
        .map(|(process, stats)| (process.pid, (process, stats)))
        .collect()
}

fn parse_ps_row(mut line: &str, timestamp: Instant) -> Option<(Process, RawStats)> {
    // Keep the last column intact: executable paths can contain spaces.
    let mut field = || {
        let (value, rest) = line.trim_start().split_once(char::is_whitespace)?;
        line = rest;
        Some(value)
    };
    let pid = field()?.parse().ok()?;
    let parent = field()?.parse().ok()?;
    let state = match field()?.as_bytes().first()? {
        b'R' => ProcessState::Running,
        b'S' | b'I' => ProcessState::Sleeping,
        b'U' => ProcessState::SleepingUninterruptible,
        b'T' => ProcessState::Stopped,
        b'Z' => ProcessState::Zombie,
        _ => ProcessState::Unknown,
    };
    let (time, fraction) = field()?.split_once('.')?;
    let seconds = time.split(':').try_fold(0u64, |n, part| {
        n.checked_mul(60)?.checked_add(part.parse().ok()?)
    })?;
    if fraction.len() != 2 {
        return None;
    }
    let cpu_ticks = seconds
        .checked_mul(100)?
        .checked_add(fraction.parse().ok()?)?;
    let memory_usage = field()?.parse::<u64>().ok()?.checked_mul(1024)?;
    let start = [field()?, field()?, field()?, field()?, field()?].join(" ");
    let exe = line.trim();
    let process = Process {
        pid,
        parent,
        name: exe.rsplit('/').next()?.to_string(),
        exe: exe.to_string(),
        state: state as i32,
        usage_stats: ProcessUsageStats {
            memory_usage,
            ..Default::default()
        },
        ..Default::default()
    };
    let stats = RawStats {
        start: ProcessStart::Ps(start),
        cpu_ticks,
        disk_bytes: None,
        timestamp,
        mach_time: 0,
    };
    Some((process, stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_rates_reset_on_reuse_and_counter_regression() {
        let sample = RawStats {
            start: ProcessStart::Native(123, 42),
            cpu_ticks: 100,
            disk_bytes: Some((20, 30)),
            timestamp: Instant::now(),
            mach_time: 100,
        };
        let mut next = RawStats {
            start: ProcessStart::Native(123, 42),
            cpu_ticks: 400,
            disk_bytes: Some((220, 430)),
            timestamp: sample.timestamp + std::time::Duration::from_secs(2),
            mach_time: 300,
        };
        let (cpu, disk) = sample.rates(None);
        assert!(cpu.is_nan() && disk.is_nan());
        assert_eq!(next.rates(Some(&sample)), (150.0, 300.0));
        next.start = ProcessStart::Native(123, 43);
        let (cpu, disk) = next.rates(Some(&sample));
        assert!(cpu.is_nan() && disk.is_nan());
        next.start = ProcessStart::Native(123, 42);
        next.disk_bytes = Some((0, 430));
        next.cpu_ticks = 100;
        let (cpu, disk) = next.rates(Some(&sample));
        assert_eq!(cpu, 0.0);
        assert!(disk.is_nan());
    }

    #[test]
    fn ps_fallback_preserves_paths_and_scales_time_and_rss() {
        let now = Instant::now();
        let row = "  555 1 Ss  11:24.88  22960 Sun Dec  6 12:48:48 2026   /path/My App";
        let (process, first) = parse_ps_row(row, now).unwrap();
        assert_eq!((process.pid, process.parent), (555, 1));
        assert_eq!(process.name, "My App");
        assert_eq!(process.usage_stats.memory_usage, 22960 * 1024);
        let (_, next) = parse_ps_row(
            &row.replace("24.88", "25.38"),
            now + std::time::Duration::from_secs(2),
        )
        .unwrap();
        let (cpu, disk) = next.rates(Some(&first));
        assert_eq!(cpu, 25.0);
        assert!(disk.is_nan());
        assert!(parse_ps_row("invalid", now).is_none());
    }

    #[test]
    fn process_ticks_match_the_native_cpu_clock() {
        use mach2::mach_time::{mach_timebase_info, mach_timebase_info_data_t};
        let cpu_ns = || unsafe {
            let mut ts: libc::timespec = std::mem::zeroed();
            assert_eq!(
                libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts),
                0
            );
            ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
        };
        let mut scale = mach_timebase_info_data_t { numer: 0, denom: 0 };
        assert_eq!(unsafe { mach_timebase_info(&mut scale) }, 0);
        let ticks = || read_proc_task_info(std::process::id()).unwrap().cpu_ticks;
        let (start, before) = (cpu_ns(), ticks());
        while cpu_ns() - start < 30_000_000 {
            std::hint::spin_loop();
        }
        let elapsed = cpu_ns() - start;
        let measured = (ticks() - before) as f64 * scale.numer as f64 / scale.denom as f64;
        assert!((0.8..1.2).contains(&(measured / elapsed as f64)));
    }

    #[test]
    fn native_process_data_and_arguments() {
        let pid = std::process::id();
        let info = read_proc_task_info(pid).expect("own task info");
        assert!(info.resident_bytes > 0);
        assert!(info.thread_count > 0);
        assert!(!read_proc_name(pid).is_empty());
        assert!(!read_proc_exe(pid).is_empty());
        assert!(!read_proc_cmdline(pid).is_empty());

        let mut data = 3i32.to_ne_bytes().to_vec();
        data.extend_from_slice(b"/bin/test\0\0test\0\0last\0ENV=value\0");
        assert_eq!(parse_proc_cmdline(&data), ["test", "", "last"]);
        assert!(parse_proc_cmdline(&[0, 0, 0]).is_empty());
    }
}

// BSD process states from sys/proc.h
fn map_proc_state(status: u32) -> ProcessState {
    match status {
        1 => ProcessState::Unknown,  // SIDL
        2 => ProcessState::Running,  // SRUN
        3 => ProcessState::Sleeping, // SSLEEP
        4 => ProcessState::Stopped,  // SSTOP
        5 => ProcessState::Zombie,   // SZOMB
        _ => ProcessState::Unknown,
    }
}
