/* src/apps.rs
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
use std::path::Path;
use std::process::Command;

use magpie_platform::apps::{App, Icon, IconKind};
use magpie_platform::processes::Process;
use magpie_platform::Mutex;

pub struct AppCache {
    apps: Vec<App>,
    icons: HashMap<String, Icon>,
    unresolved_icons: HashMap<String, String>,
}

impl magpie_platform::apps::AppCache for AppCache {
    fn new() -> Self {
        Self {
            apps: Vec::new(),
            icons: HashMap::new(),
            unresolved_icons: HashMap::new(),
        }
    }

    fn refresh(&mut self, processes: &Mutex<HashMap<u32, Process>>) {
        self.apps.clear();

        // Do not hold the shared process cache while reading plists or icons.
        let mut bundles: HashMap<String, Vec<(bool, u32)>> = HashMap::new();
        for (&pid, process) in processes.lock().iter() {
            let Some(path) = bundle_path_from_exe(&process.exe) else {
                continue;
            };
            let main = process.exe[path.len()..]
                .strip_prefix("/Contents/MacOS/")
                .is_some_and(|name| !name.contains('/'));
            bundles.entry(path).or_default().push((!main, pid));
        }

        // More than one copy of the same bundle can be running. The client keys
        // apps by bundle identifier, so combine their PIDs before sending them.
        let mut apps = HashMap::<String, (App, Vec<(bool, u32)>)>::new();
        let mut bundles = bundles.into_iter().collect::<Vec<_>>();
        bundles.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for (command, pids) in bundles {
            let Some((id, name, icon)) = read_bundle_info(&command) else {
                continue;
            };

            if let Some(icon_path) = icon {
                if !self.icons.contains_key(&id) && !self.unresolved_icons.contains_key(&id) {
                    self.unresolved_icons.insert(id.clone(), icon_path);
                }
            } else if !self.icons.contains_key(&id) {
                self.icons.insert(
                    id.clone(),
                    Icon {
                        icon: Some(IconKind::Empty(Default::default())),
                    },
                );
            }

            let (_, members) = apps.entry(id.clone()).or_insert_with(|| {
                (
                    App {
                        id,
                        name,
                        command,
                        background: false,
                        pids: Vec::new(),
                    },
                    Vec::new(),
                )
            });
            members.extend(pids);
        }
        for (mut app, mut members) in apps.into_values() {
            members.sort_unstable();
            app.pids = members.into_iter().map(|(_, pid)| pid).collect();
            self.apps.push(app);
        }

        self.apps
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        if !self.unresolved_icons.is_empty() {
            self.refresh_icons();
        }
    }

    fn refresh_icons(&mut self) {
        for (app_id, path) in self.unresolved_icons.drain() {
            let icon = match std::fs::read(&path) {
                Ok(bytes) => Icon {
                    icon: Some(IconKind::Data(bytes)),
                },
                Err(e) => {
                    log::debug!("Failed to read icon {path} for {app_id}: {e}");
                    Icon {
                        icon: Some(IconKind::Id(path)),
                    }
                }
            };
            self.icons.insert(app_id, icon);
        }
    }

    fn cached_entries(&self) -> &[App] {
        &self.apps
    }

    fn cached_icons(&self) -> HashMap<String, Icon> {
        self.icons.clone()
    }
}

fn bundle_path_from_exe(exe: &str) -> Option<String> {
    let lower = exe.to_ascii_lowercase();
    // Nested helper bundles (e.g. renderers) belong to the outer application.
    let pos = lower.find(".app/")?;
    Some(exe[..pos + 4].to_string())
}

fn icns_to_png(icns_path: &str) -> Option<String> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    icns_path.hash(&mut hasher);
    let hash = hasher.finish();

    let cache_dir = std::env::temp_dir().join("missioncenter-icons");
    let _ = std::fs::create_dir_all(&cache_dir);
    let png_path = cache_dir.join(format!("{:016x}.png", hash));

    if png_path.exists() {
        return Some(png_path.to_string_lossy().into_owned());
    }

    let status = Command::new("/usr/bin/sips")
        .args([
            "-s",
            "format",
            "png",
            icns_path,
            "--out",
            png_path.to_str()?,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;

    if status.success() && png_path.exists() {
        Some(png_path.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn read_bundle_info(bundle_path: &str) -> Option<(String, String, Option<String>)> {
    let plist_path = format!("{}/Contents/Info.plist", bundle_path);
    let plist = plist::Value::from_file(plist_path).ok()?;
    let info = plist.as_dictionary()?;
    let string = |key: &str| {
        let value = info.get(key)?.as_string()?.trim();
        (!value.is_empty()).then(|| value.to_string())
    };
    let bundle_id = string("CFBundleIdentifier")?;

    let name = string("CFBundleDisplayName")
        .or_else(|| string("CFBundleName"))
        .unwrap_or_else(|| {
            Path::new(bundle_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&bundle_id)
                .to_string()
        });

    let icon = string("CFBundleIconFile")
        .or_else(|| string("CFBundleIconName"))
        .and_then(|icon_file| {
            let icon_file = if icon_file.ends_with(".icns") {
                icon_file
            } else {
                format!("{}.icns", icon_file)
            };
            let icns_path = format!("{}/Contents/Resources/{}", bundle_path, icon_file);
            if Path::new(&icns_path).exists() {
                icns_to_png(&icns_path)
            } else {
                None
            }
        });

    Some((bundle_id, name, icon))
}
