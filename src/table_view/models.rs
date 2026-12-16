/* table_view/models.rs
 *
 * Copyright 2026 Mission Center Developers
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

use std::collections::{HashMap, HashSet};

use gtk::gio;
use gtk::prelude::*;
use gtk::subclass::prelude::ObjectSubclassIsExt;

use magpie_types::apps::App;
use magpie_types::processes::{Process, ProcessUsageStats};
use magpie_types::services::Service;

use crate::table_view::cached_icon::LightCachedIcon;
use crate::table_view::row_model::{ContentType, RowModel, RowModelBuilder, SectionType};

use super::settings::is_tree_view;

pub fn update_app_icons(
    app_map: &HashMap<String, App>,
    process_map: &HashMap<u32, Process>,
    app_icons: &mut HashMap<u32, LightCachedIcon>,
) {
    app_icons.clear();

    for app in app_map.values() {
        let icon = LightCachedIcon::AppCachedKey(app.id.clone(), 16);
        for pid in &app.pids {
            app_icons.insert(*pid, icon.clone());
        }
    }

    if !is_tree_view() {
        propagate_app_icons(process_map, app_icons);
    }
}

pub fn update_apps(
    app_map: &HashMap<String, App>,
    process_map: &HashMap<u32, Process>,
    process_model_map: &HashMap<u32, RowModel>,
    list: &gio::ListStore,
) {
    let mut has_died = HashSet::new();
    let mut does_exist = HashSet::new();

    list.iter::<RowModel>().flatten().for_each(|row_model| {
        let app_id = row_model.id();
        let app_id = app_id.to_string();
        if let Some(app) = app_map.get(&app_id) {
            update_app(app, process_map, process_model_map, row_model);

            does_exist.insert(app_id);
        } else {
            has_died.insert(app_id);
        }
    });

    list.retain(|object| {
        object
            .downcast_ref::<RowModel>()
            .map(|rm| !has_died.contains(rm.id().as_str()))
            .unwrap_or(false)
    });

    for (_, app) in app_map
        .iter()
        .filter(|(id, _)| !does_exist.contains(id.as_str()))
    {
        let row_model = RowModelBuilder::new()
            .content_type(ContentType::App)
            .section_type(SectionType::FirstSection)
            .light_cached_icon(LightCachedIcon::AppCachedKey(app.id.clone(), 24))
            .id(&app.id)
            .name(&app.name)
            .build();
        list.append(&row_model);

        update_app(app, process_map, process_model_map, row_model);
    }
}

/// Hide the init process as before, but keep every visible subtree even if
/// its parent exited or is not readable by this user.
pub fn process_roots(processes: &HashMap<u32, Process>, flat: bool) -> HashSet<u32> {
    processes
        .values()
        .filter(|p| p.pid > 1 && (flat || p.parent <= 1 || !processes.contains_key(&p.parent)))
        .map(|p| p.pid)
        .collect()
}

pub fn update_processes(
    process_map: &HashMap<u32, Process>,
    pids: HashSet<u32>,
    list: &gio::ListStore,
    app_icons: &HashMap<u32, LightCachedIcon>,
    icon: &LightCachedIcon,
    use_merged_stats: bool,
    section_type: SectionType,
    parent_service: Option<&Service>,
    model_map: &mut HashMap<u32, RowModel>,
) {
    let mut does_exist = HashSet::new();
    let mut has_died = HashSet::new();

    list.iter::<RowModel>().flatten().for_each(|row_model| {
        let pid = row_model.pid();
        if pids.contains(&pid) {
            if let Some(process) = process_map.get(&pid) {
                update_process(
                    process_map,
                    &process,
                    row_model,
                    app_icons,
                    icon,
                    use_merged_stats,
                    section_type,
                    parent_service,
                    model_map,
                );

                does_exist.insert(pid);
            } else {
                has_died.insert(pid);
            }
        } else {
            has_died.insert(pid);
        }
    });

    list.retain(|object| {
        object
            .downcast_ref::<RowModel>()
            .map(|rm| !has_died.contains(&rm.pid()))
            .unwrap_or(false)
    });

    for process in pids
        .iter()
        .filter(|pid| !does_exist.contains(pid))
        .filter_map(|pid| process_map.get(&pid))
    {
        let command_line = process.cmd.join(" ");

        let pretty_name = if process.exe.is_empty() {
            if let Some(cmd) = process.cmd.first() {
                let mut cmd = cmd
                    .split_ascii_whitespace()
                    .next()
                    .and_then(|s| s.split('/').last())
                    .unwrap_or(&process.name);
                if let Some(s) = cmd.strip_suffix(':') {
                    cmd = s;
                }
                cmd.trim()
            } else {
                process.name.trim()
            }
        } else {
            let exe_name = process.exe.split('/').last().unwrap_or(&process.name);
            if exe_name.starts_with("wine") {
                if process.cmd.is_empty() {
                    process.name.trim()
                } else {
                    process.cmd[0]
                        .split("\\")
                        .last()
                        .unwrap_or(&process.name)
                        .split("/")
                        .last()
                        .unwrap_or(&process.name)
                        .trim()
                }
            } else {
                exe_name.trim()
            }
        };

        let row_model = RowModelBuilder::new()
            .content_type(ContentType::Process)
            .section_type(section_type)
            .id(&process.pid.to_string())
            .pid(process.pid)
            .name(pretty_name)
            .command_line(&command_line)
            .build();
        list.append(&row_model);

        update_process(
            process_map,
            &process,
            row_model,
            app_icons,
            icon,
            use_merged_stats,
            section_type,
            parent_service,
            model_map,
        );
    }
}

pub fn update_services(
    process_map: &HashMap<u32, Process>,
    services: &HashMap<u64, Service>,
    list: &gio::ListStore,
    app_icons: &HashMap<u32, LightCachedIcon>,
    icon: &LightCachedIcon,
    use_merged_stats: bool,
    section_type: SectionType,
) {
    let mut has_died = HashSet::new();
    let mut does_exist = HashSet::new();

    list.iter::<RowModel>().flatten().for_each(|row_model| {
        let service_id = row_model.service_id();
        if let Some(service) = services.get(&service_id) {
            update_service(
                process_map,
                &row_model,
                service,
                app_icons,
                icon,
                use_merged_stats,
            );

            does_exist.insert(service_id);
        } else {
            has_died.insert(service_id);
        }
    });

    list.retain(|object| {
        !has_died.contains(&object.downcast_ref::<RowModel>().unwrap().service_id())
    });

    let new_rows = services
        .values()
        .filter(|service| !does_exist.contains(&service.id))
        .map(|service| {
            let row_model = RowModelBuilder::new()
                .id(&service.id.to_string())
                .content_type(ContentType::Service)
                .section_type(section_type)
                .service_id(service.id)
                .name(&service.name)
                .description(service.description.as_deref().unwrap_or_default())
                .file_path(&service.file_path())
                .user(&service.user.clone().unwrap_or("".to_string()))
                .group(&service.group.clone().unwrap_or("".to_string()))
                .light_cached_icon(LightCachedIcon::StringPayload(service_icon(service)))
                .build();

            update_service(
                process_map,
                &row_model,
                service,
                app_icons,
                icon,
                use_merged_stats,
            );

            row_model
        })
        .collect::<Vec<_>>();

    if !new_rows.is_empty() {
        list.splice(list.n_items(), 0, &new_rows);
    }
}

fn update_app(
    app: &App,
    process_map: &HashMap<u32, Process>,
    process_model_map: &HashMap<u32, RowModel>,
    row_model: RowModel,
) {
    let primary_processes = primary_processes(app, process_map);

    // The macOS backend orders the bundle's main executable before helpers.
    let pid = app
        .pids
        .iter()
        .find(|pid| primary_processes.contains(pid))
        .copied();
    row_model.set_pid(pid.unwrap_or_default());
    row_model.set_app_pids(stoppable_pids(&primary_processes, process_map));
    if row_model.running_in_background() != app.background {
        row_model.set_running_in_background(app.background);
    }

    let list = row_model.children();

    // Apps and processes are refreshed asynchronously; a PID can disappear
    // between the two snapshots.
    if primary_processes.is_empty() {
        clear_children(&list);
        set_empty_stats(&row_model);
        return;
    }

    row_model
        .imp()
        .set_light_icon(LightCachedIcon::AppCachedKey(app.id.clone(), 24));

    let displayed_processes = if !is_tree_view() {
        let mut pids = HashSet::new();
        for pid in &primary_processes {
            collect_process_subtree(process_map, *pid, &mut pids);
        }
        pids
    } else {
        primary_processes.clone()
    };

    list.retain(|object| {
        object
            .downcast_ref::<RowModel>()
            .map(|rm| {
                displayed_processes.contains(&rm.pid())
                    && process_model_map.get(&rm.pid()) == Some(rm)
            })
            .unwrap_or(false)
    });

    let does_exist: HashSet<u32> = list
        .iter::<RowModel>()
        .flatten()
        .map(|rm| rm.pid())
        .collect();

    let mut usage_stats = empty_stats();

    for process in primary_processes
        .iter()
        .filter_map(|pid| process_map.get(pid))
    {
        usage_stats.merge(&process.merged_usage_stats(&process_map));
    }

    for pid in displayed_processes
        .iter()
        .filter(|pid| !does_exist.contains(pid))
    {
        if let Some(process_model) = process_model_map.get(pid) {
            list.append(process_model);
        }
    }

    set_stats(&row_model, &usage_stats);
}

fn update_process(
    process_map: &HashMap<u32, Process>,
    process: &Process,
    row_model: RowModel,
    app_icons: &HashMap<u32, LightCachedIcon>,
    icon: &LightCachedIcon,
    use_merged_stats: bool,
    section_type: SectionType,
    parent_service: Option<&Service>,
    model_map: &mut HashMap<u32, RowModel>,
) {
    let usage_stats = if use_merged_stats {
        &process.merged_usage_stats(&process_map)
    } else {
        &process.usage_stats
    };

    let icon = if let Some(icon) = app_icons.get(&process.pid) {
        icon
    } else {
        icon
    };

    row_model.imp().set_light_icon(icon.clone());

    set_stats(&row_model, usage_stats);
    if let Some(parent_service) = parent_service {
        set_service(&row_model, parent_service);
    }

    if !is_tree_view() {
        clear_children(&row_model.children());
    } else {
        update_processes(
            process_map,
            process.children.clone().drain(..).collect(),
            &row_model.children(),
            app_icons,
            icon,
            use_merged_stats,
            section_type,
            parent_service,
            model_map,
        );
    }

    model_map.insert(process.pid, row_model);
}

fn update_service(
    process_map: &HashMap<u32, Process>,
    row_model: &RowModel,
    service: &Service,
    app_icons: &HashMap<u32, LightCachedIcon>,
    icon: &LightCachedIcon,
    use_merged_stats: bool,
) {
    set_service(&row_model, service);

    row_model
        .imp()
        .set_light_icon(LightCachedIcon::StringPayload(service_icon(&service)));

    row_model.set_pid(service.pid.clone().unwrap_or_default());
    row_model.set_user(service.user.clone().unwrap_or_default());
    row_model.set_group(service.group.clone().unwrap_or_default());

    if let Some(pid) = service.pid {
        if let Some(process) = process_map.get(&pid) {
            let usage_stats = process.merged_usage_stats(&process_map);

            set_stats(&row_model, &usage_stats);
        } else {
            set_empty_stats(&row_model);
        }

        let app_children = row_model.children();

        let process_pids = if !is_tree_view() {
            let mut pids = HashSet::new();
            collect_process_subtree(process_map, pid, &mut pids);
            pids
        } else {
            HashSet::from([pid])
        };

        app_children.retain(|child| {
            child
                .downcast_ref::<RowModel>()
                .map(|rm| process_pids.contains(&rm.pid()))
                .unwrap_or(false)
        });

        update_processes(
            process_map,
            process_pids,
            &app_children,
            app_icons,
            icon,
            use_merged_stats,
            row_model.section_type(),
            Some(service),
            &mut HashMap::new(),
        );
    } else {
        clear_children(&row_model.children());

        set_empty_stats(&row_model);
    }
}

fn clear_children(list: &gio::ListStore) {
    if list.n_items() > 0 {
        list.remove_all();
    }
}

fn empty_stats() -> ProcessUsageStats {
    ProcessUsageStats {
        cpu_usage: f32::NAN,
        disk_usage: f32::NAN,
        ..Default::default()
    }
}

fn set_empty_stats(row_model: &RowModel) {
    row_model.set_cpu_usage(-1.0);
    row_model.set_memory_usage(-1);
    row_model.set_disk_usage(-1.0);
    row_model.set_swap_usage(0);
    row_model.set_network_usage(0.0);
    row_model.set_gpu_usage(0.0);
    row_model.set_gpu_memory_usage(0);
}

fn set_stats(row_model: &RowModel, usage_stats: &ProcessUsageStats) {
    // NaN is valid in protobuf but not in a GObject float property.
    row_model.set_cpu_usage(if usage_stats.cpu_usage.is_finite() {
        usage_stats.cpu_usage
    } else {
        -1.0
    });
    row_model.set_memory_usage(usage_stats.memory_usage as i64);
    row_model.set_swap_usage(usage_stats.swap_usage);
    row_model.set_disk_usage(if usage_stats.disk_usage.is_finite() {
        usage_stats.disk_usage
    } else {
        -1.0
    });
    row_model.set_network_usage(usage_stats.network_usage);
    row_model.set_gpu_usage(usage_stats.gpu_usage);
    row_model.set_gpu_memory_usage(usage_stats.gpu_memory_usage);
}

fn service_icon(service: &Service) -> String {
    if service.running {
        "service-running".into()
    } else {
        if service.failed {
            "service-failed".into()
        } else if service.enabled {
            "service-stopped".into()
        } else {
            "service-disabled".into()
        }
    }
}

fn set_service(row_model: &RowModel, service: &Service) {
    row_model.set_service_running(service.running);
    row_model.set_service_enabled(service.enabled);
    row_model.set_service_failed(service.failed);
    row_model.set_service_stopped(!service.running && !service.failed && service.enabled);
}

fn primary_processes(app: &App, process_map: &HashMap<u32, Process>) -> HashSet<u32> {
    let members: HashSet<_> = app
        .pids
        .iter()
        .copied()
        .filter(|pid| *pid != 0 && process_map.contains_key(pid))
        .collect();
    // An unbundled process can sit between the main executable and a helper.
    // Only sum the topmost roots, since each includes its entire subtree.
    members
        .iter()
        .copied()
        .filter(|pid| {
            let mut parent = process_map[pid].parent;
            for _ in 0..process_map.len() {
                if members.contains(&parent) {
                    return false;
                }
                let Some(ancestor) = process_map.get(&parent) else {
                    break;
                };
                parent = ancestor.parent;
            }
            true
        })
        .collect()
}

fn stoppable_pids(
    primary_processes: &HashSet<u32>,
    process_map: &HashMap<u32, Process>,
) -> Vec<u32> {
    primary_processes
        .iter()
        .filter_map(|pid| {
            process_map
                .get(pid)
                .and_then(|process| find_stoppable_process(process, process_map))
        })
        .collect()
}

fn find_stoppable_process(process: &Process, process_map: &HashMap<u32, Process>) -> Option<u32> {
    if process.name != "bwrap" {
        return Some(process.pid);
    }

    for child in &process.children {
        if let Some(stoppable) = process_map
            .get(child)
            .and_then(|process| find_stoppable_process(process, process_map))
        {
            return Some(stoppable);
        }
    }

    None
}

pub(crate) fn collect_process_subtree(
    process_map: &HashMap<u32, Process>,
    pid: u32,
    pids: &mut HashSet<u32>,
) {
    if !pids.insert(pid) {
        return;
    }

    if let Some(process) = process_map.get(&pid) {
        for child in &process.children {
            collect_process_subtree(process_map, *child, pids);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, children: Vec<u32>) -> Process {
        Process {
            pid,
            parent,
            children,
            usage_stats: ProcessUsageStats {
                cpu_usage: 0.2,
                disk_usage: 1024.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn missing_parents_do_not_hide_other_trees() {
        let processes = HashMap::from([
            (5, process(5, 1, vec![6])),
            (6, process(6, 5, vec![])),
            (7, process(7, 99, vec![])),
        ]);
        assert_eq!(process_roots(&processes, false), HashSet::from([5, 7]));
        assert_eq!(process_roots(&processes, true), HashSet::from([5, 6, 7]));
    }

    #[test]
    fn app_pid_and_totals_follow_live_roots_without_counting_helpers_twice() {
        let processes = HashMap::from([
            (5, process(5, 1, vec![6])),
            (6, process(6, 5, vec![7])),
            (7, process(7, 6, vec![])),
            (8, process(8, 1, vec![])),
        ]);
        let app = App {
            pids: vec![42, 8, 5, 7],
            ..Default::default()
        };
        let row = RowModel::new(ContentType::App);
        update_app(&app, &processes, &HashMap::new(), row.clone());
        assert_eq!(row.pid(), 8);
        assert_eq!(row.disk_usage(), 4096.0);
        assert!((row.cpu_usage() - 0.8).abs() < 0.001);
        update_app(&app, &HashMap::new(), &HashMap::new(), row.clone());
        assert_eq!(row.pid(), 0);
        assert!(row.app_pids().is_empty());
        assert!(row.cpu_usage() < 0.0 && row.disk_usage() < 0.0);
    }

    #[test]
    fn service_pid_survives_missing_stats_and_clears_on_stop() {
        let row = RowModel::new(ContentType::Service);
        let service = Service {
            pid: Some(31),
            running: true,
            ..Default::default()
        };
        let update = |service: &Service, processes: &HashMap<u32, Process>| {
            update_service(
                processes,
                &row,
                service,
                &HashMap::new(),
                &Default::default(),
                false,
            );
        };
        let processes = HashMap::from([(31, process(31, 1, vec![]))]);
        let empty = HashMap::new();
        update(&service, &processes);
        assert_eq!(row.pid(), 31);
        assert_eq!(row.disk_usage(), 1024.0);
        assert_eq!(row.children().n_items(), 1);
        assert_eq!(row.memory_usage(), 0); // A measured zero is available.
        update(&service, &empty);
        assert!(row.memory_usage() < 0);
        assert_eq!(row.pid(), 31);
        assert!(row.cpu_usage() < 0.0 && row.disk_usage() < 0.0);
        let stopped = Service::default();
        update(&stopped, &empty);
        assert_eq!(row.pid(), 0);
        assert_eq!(row.children().n_items(), 0);
        assert!(row.memory_usage() < 0);
        update(&service, &processes);
        assert_eq!(row.memory_usage(), 0);
    }
}

fn propagate_app_icons(
    process_map: &HashMap<u32, Process>,
    app_icons: &mut HashMap<u32, LightCachedIcon>,
) {
    let mut stack: Vec<u32> = app_icons.keys().copied().collect();
    while let Some(pid) = stack.pop() {
        let (Some(process), Some(icon)) = (process_map.get(&pid), app_icons.get(&pid).cloned())
        else {
            continue;
        };

        for child in &process.children {
            if !app_icons.contains_key(child) {
                app_icons.insert(*child, icon.clone());
                stack.push(*child);
            }
        }
    }
}
