/* src/services.rs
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
use std::hash::{Hash, Hasher};
use std::num::NonZeroU32;
use std::process::Command;

use magpie_platform::services::Service;

pub struct ServiceCache {
    user: HashMap<u64, Service>,
    system: HashMap<u64, Service>,
}

impl magpie_platform::services::ServiceCache for ServiceCache {
    fn new() -> Self {
        Self {
            user: HashMap::new(),
            system: HashMap::new(),
        }
    }

    fn refresh(&mut self) {
        let gui = gui_domain();
        self.user = read_domain(&gui).unwrap_or_else(|| {
            launchctl(&["list"])
                .map(|text| parse_jobs(&gui, text.lines()))
                .unwrap_or_default()
        });
        self.system = read_domain("system").unwrap_or_default();
    }

    fn user_entries(&self) -> &HashMap<u64, Service> {
        &self.user
    }

    fn system_entries(&self) -> &HashMap<u64, Service> {
        &self.system
    }
}

pub struct ServiceManager;

impl magpie_platform::services::ServiceManager for ServiceManager {
    type ServiceCache = ServiceCache;

    fn new() -> Self {
        Self
    }

    fn logs(&self, _sc: &Self::ServiceCache, _id: u64, _pid: Option<NonZeroU32>) -> Option<String> {
        None
    }

    fn start(&self, sc: &Self::ServiceCache, id: u64) {
        run_user_action(sc, id, &["kickstart"]);
    }

    fn stop(&self, sc: &Self::ServiceCache, id: u64) {
        run_user_action(sc, id, &["kill", "SIGTERM"]);
    }

    fn restart(&self, sc: &Self::ServiceCache, id: u64) {
        run_user_action(sc, id, &["kickstart", "-k"]);
    }

    fn enable(&self, sc: &Self::ServiceCache, id: u64) {
        run_user_action(sc, id, &["enable"]);
    }

    fn disable(&self, sc: &Self::ServiceCache, id: u64) {
        run_user_action(sc, id, &["disable"]);
    }
}

fn gui_domain() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}

fn run_user_action(sc: &ServiceCache, id: u64, args: &[&str]) {
    // System jobs are read-only. Never target a GUI job with the same label.
    if let Some(service) = sc.user.get(&id) {
        let _ = Command::new("/bin/launchctl")
            .args(args)
            .arg(format!("{}/{}", gui_domain(), service.name))
            .output();
    }
}

fn service_id(domain: &str, label: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (domain, label).hash(&mut hasher);
    hasher.finish()
}

fn launchctl(args: &[&str]) -> Option<String> {
    let out = Command::new("/bin/launchctl").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn read_domain(domain: &str) -> Option<HashMap<u64, Service>> {
    parse_domain(domain, &launchctl(&["print", domain])?)
}

fn parse_domain(domain: &str, text: &str) -> Option<HashMap<u64, Service>> {
    let mut lines = text.lines().map(str::trim);
    lines.find(|line| *line == "services = {")?;
    let mut jobs = parse_jobs(domain, lines.take_while(|line| *line != "}"));
    // Overrides alone are not proof that a service is still installed.
    let overrides = text
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "disabled services = {")
        .skip(1)
        .take_while(|line| *line != "}");
    for line in overrides {
        let Some((label, value)) = line.split_once("=>") else {
            continue;
        };
        let label = label.trim().trim_matches('"');
        if let Some(job) = jobs.get_mut(&service_id(domain, label)) {
            job.enabled = value.trim() != "disabled";
        }
    }
    (!jobs.is_empty()).then_some(jobs)
}

fn parse_jobs<'a>(domain: &str, lines: impl Iterator<Item = &'a str>) -> HashMap<u64, Service> {
    let mut jobs = HashMap::new();
    for line in lines {
        // Both print and list use PID, last exit status, then the full label.
        let Some((pid, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let Some((status, label)) = rest.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        let label = label.trim();
        if label.is_empty() {
            continue;
        }
        let pid = match pid {
            "-" | "0" => None,
            _ => match pid.parse::<NonZeroU32>() {
                Ok(pid) => Some(pid.get()),
                Err(_) => continue,
            },
        };
        let id = service_id(domain, label);
        jobs.insert(
            id,
            Service {
                id,
                name: label.to_string(),
                running: pid.is_some(),
                failed: pid.is_none() && status.parse::<i32>().is_ok_and(|n| n != 0),
                enabled: true,
                pid,
                ..Default::default()
            },
        );
    }
    jobs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_launchd_domains_and_overrides() {
        let text = r#"system = {
            services = {
                101    (pe)    org.example.worker
                0       -      org.example.idle
                0       1      org.example.failed
                23     -15     org.example.restarted
                0      (jt)    org.example.disabled
            }
            endpoints = {
                12     0       not.a.job
            }
            disabled services = {
                "org.example.disabled" => disabled
                "org.example.worker" => enabled
                "org.example.removed" => disabled
            }
        }"#;
        let jobs = parse_domain("system", text).unwrap();
        assert_eq!(jobs.len(), 5);
        let job = |label| &jobs[&service_id("system", label)];
        assert_eq!(job("org.example.worker").pid, Some(101));
        assert!(job("org.example.restarted").running);
        assert!(!job("org.example.restarted").failed);
        assert!(!job("org.example.disabled").enabled);
        assert!(!job("org.example.idle").running);
        assert!(job("org.example.failed").failed);
        assert_ne!(service_id("system", "same"), service_id("gui/501", "same"));
        assert!(parse_domain("system", "unrecognized").is_none());
    }

    #[test]
    fn list_fallback_handles_whitespace_and_more_than_64_jobs() {
        let mut text = String::from("PID\tStatus\tLabel\n-\t-9\torg.example.failed\n");
        for n in 1..=128 {
            text.push_str(&format!(" {n}\t  0   job {n}\n"));
        }
        let jobs = parse_jobs("gui/501", text.lines());
        assert_eq!(jobs.len(), 129);
        assert!(jobs[&service_id("gui/501", "org.example.failed")].failed);
        assert_eq!(jobs[&service_id("gui/501", "job 128")].pid, Some(128));
    }
}
