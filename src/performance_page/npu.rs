/* performance_page/npu.rs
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

use std::cell::{Cell, OnceCell, RefCell};

use adw::subclass::prelude::*;
use glib::{ParamSpec, Properties, Value};
use gtk::{gio, glib, prelude::*};

use magpie_types::npus::{Npu, PowerState};

use crate::application::INTERVAL_STEP;
use crate::i18n::*;
use crate::performance_page::widgets::{
    AnimationFrame, DatasetGroup, GraphWidget, GraphWidgetSettingsExt,
};
use crate::performance_page::PageExt;
use crate::{to_short_human_readable_time, DataType};

mod imp {
    use super::*;

    #[derive(Properties)]
    #[properties(wrapper_type = super::PerformancePageNpu)]
    #[derive(gtk::CompositeTemplate)]
    #[template(resource = "/io/missioncenter/MissionCenter/ui/performance_page/npu.ui")]
    pub struct PerformancePageNpu {
        #[template_child]
        pub title_npu_name: TemplateChild<gtk::Label>,
        #[template_child]
        pub title_device_name: TemplateChild<gtk::Label>,
        #[template_child]
        pub usage_graph: TemplateChild<GraphWidget>,
        #[template_child]
        pub usage_graph_max_duration: TemplateChild<gtk::Label>,

        #[template_child]
        pub context_menu: TemplateChild<gtk::Popover>,

        #[property(get = Self::name, set = Self::set_name, type = String)]
        name: RefCell<String>,
        #[property(get, set)]
        base_color: Cell<gtk::gdk::RGBA>,
        #[property(get, set)]
        summary_mode: Cell<bool>,

        #[property(get = Self::infobar_content, type = Option < gtk::Widget >)]
        pub infobar_content: OnceCell<gtk::Grid>,

        pub utilization: OnceCell<gtk::Label>,
        pub box_memory: OnceCell<gtk::Box>,
        pub memory_used: OnceCell<gtk::Label>,
        pub box_clock_speed: OnceCell<gtk::Box>,
        pub clock_speed: OnceCell<gtk::Label>,
        pub box_power_state: OnceCell<gtk::Box>,
        pub power_state: OnceCell<gtk::Label>,
        pub driver: OnceCell<gtk::Label>,
        pub box_pci_slot: OnceCell<gtk::Box>,
        pub pci_slot: OnceCell<gtk::Label>,
    }

    impl Default for PerformancePageNpu {
        fn default() -> Self {
            Self {
                title_npu_name: Default::default(),
                title_device_name: Default::default(),
                usage_graph: Default::default(),
                usage_graph_max_duration: Default::default(),
                context_menu: Default::default(),

                name: RefCell::new(String::new()),
                base_color: Cell::new(gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 1.0)),
                summary_mode: Cell::new(false),

                infobar_content: Default::default(),

                utilization: Default::default(),
                box_memory: Default::default(),
                memory_used: Default::default(),
                box_clock_speed: Default::default(),
                clock_speed: Default::default(),
                box_power_state: Default::default(),
                power_state: Default::default(),
                driver: Default::default(),
                box_pci_slot: Default::default(),
                pci_slot: Default::default(),
            }
        }
    }

    impl PerformancePageNpu {
        fn name(&self) -> String {
            self.name.borrow().clone()
        }

        fn set_name(&self, name: String) {
            if name == *self.name.borrow() {
                return;
            }

            self.name.replace(name);
        }

        fn infobar_content(&self) -> Option<gtk::Widget> {
            self.infobar_content.get().map(|ic| ic.clone().into())
        }
    }

    impl PerformancePageNpu {
        fn configure_actions(this: &super::PerformancePageNpu) {
            let actions = gio::SimpleActionGroup::new();
            this.insert_action_group("graph", Some(&actions));

            let action = gio::SimpleAction::new("copy", None);
            action.connect_activate({
                let this = this.downgrade();
                move |_, _| {
                    if let Some(this) = this.upgrade() {
                        let clipboard = this.clipboard();
                        clipboard.set_text(this.imp().data_summary().as_str());
                    }
                }
            });
            actions.add_action(&action);
        }

        fn configure_context_menu(this: &super::PerformancePageNpu) {
            let right_click_controller = gtk::GestureClick::new();
            right_click_controller.set_button(3); // Secondary click (AKA right click)
            right_click_controller.connect_released({
                let this = this.downgrade();
                move |_click, _n_press, x, y| {
                    if let Some(this) = this.upgrade() {
                        let this = this.imp();
                        this.context_menu
                            .set_pointing_to(Some(&gtk::gdk::Rectangle::new(
                                x.round() as i32,
                                y.round() as i32,
                                1,
                                1,
                            )));
                        this.context_menu.popup();
                    }
                }
            });
            this.add_controller(right_click_controller);
        }
    }

    impl PerformancePageNpu {
        pub fn set_static_information(this: &super::PerformancePageNpu, npu: &Npu) -> bool {
            let this = this.imp();

            this.title_device_name
                .set_text(npu.device_name.as_deref().unwrap_or(&npu.driver));

            if let Some(driver) = this.driver.get() {
                driver.set_text(&npu.driver);
            }

            if let Some(box_pci_slot) = this.box_pci_slot.get() {
                box_pci_slot.set_visible(npu.pci_slot.is_some());
            }
            if let (Some(label), Some(pci_slot)) = (this.pci_slot.get(), npu.pci_slot.as_deref()) {
                label.set_text(pci_slot);
            }

            true
        }

        pub fn update_readings(
            this: &super::PerformancePageNpu,
            npu: &Npu,
            index: Option<usize>,
        ) -> bool {
            let this = this.imp();

            if let Some(index) = index {
                this.title_npu_name
                    .set_text(&i18n_f("NPU {}", &[&index.to_string()]));
            } else {
                this.title_npu_name.set_text(&i18n("NPU"));
            }

            let utilization = npu.utilization_percent.unwrap_or(0.);
            this.usage_graph.add_data_point(vec![vec![utilization]]);
            if let Some(label) = this.utilization.get() {
                label.set_text(&format!("{:.0}%", utilization));
            }

            if let Some(box_memory) = this.box_memory.get() {
                box_memory.set_visible(npu.used_memory_bytes.is_some());
            }
            if let (Some(label), Some(used_memory)) =
                (this.memory_used.get(), npu.used_memory_bytes)
            {
                label.set_text(&crate::to_human_readable_nice(
                    used_memory as f32,
                    &DataType::MemoryBytes,
                ));
            }

            if let Some(box_clock_speed) = this.box_clock_speed.get() {
                box_clock_speed.set_visible(npu.clock_speed_mhz.is_some());
            }
            if let (Some(label), Some(clock_speed)) = (this.clock_speed.get(), npu.clock_speed_mhz)
            {
                let power_state = npu.power_state();
                // The driver reports 0 MHz whenever the device is not runtime active
                let inactive = !matches!(power_state, PowerState::Active | PowerState::Unknown);
                if inactive && clock_speed == 0 {
                    label.set_text(&power_state_label(power_state));
                } else {
                    label.set_text(&clock_speed_text(clock_speed, npu.max_clock_speed_mhz));
                }
            }

            if let Some(box_power_state) = this.box_power_state.get() {
                box_power_state.set_visible(npu.power_state.is_some());
            }
            if let Some(label) = this.power_state.get() {
                label.set_text(&power_state_label(npu.power_state()));
            }

            true
        }

        pub fn update_animations(this: &super::PerformancePageNpu, ticks: AnimationFrame) -> bool {
            this.imp().usage_graph.update_animation(ticks);

            true
        }

        fn data_summary(&self) -> String {
            let unknown = glib::GString::from(i18n("Unknown"));
            let text = |label: &OnceCell<gtk::Label>| {
                label
                    .get()
                    .filter(|l| l.is_visible())
                    .map(|l| l.text())
                    .unwrap_or(unknown.clone())
            };

            format!(
                r#"{}

    {}

    Utilization:  {}
    Memory used:  {}
    Clock speed:  {}
    Power state:  {}
    Driver:       {}
    PCI slot:     {}"#,
                self.title_npu_name.text(),
                self.title_device_name.text(),
                text(&self.utilization),
                text(&self.memory_used),
                text(&self.clock_speed),
                text(&self.power_state),
                text(&self.driver),
                text(&self.pci_slot),
            )
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PerformancePageNpu {
        const NAME: &'static str = "PerformancePageNpu";
        type Type = super::PerformancePageNpu;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PerformancePageNpu {
        fn properties() -> &'static [ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &Value, pspec: &ParamSpec) {
            self.derived_set_property(id, value, pspec);
        }

        fn property(&self, id: usize, pspec: &ParamSpec) -> Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();
            let this = obj.upcast_ref::<super::PerformancePageNpu>().clone();

            Self::configure_actions(&this);
            Self::configure_context_menu(&this);

            let sidebar_content_builder = gtk::Builder::from_resource(
                "/io/missioncenter/MissionCenter/ui/performance_page/npu_details.ui",
            );

            let _ = self.infobar_content.set(
                sidebar_content_builder
                    .object::<gtk::Grid>("root")
                    .expect("Could not find `root` object in details pane"),
            );

            fn get<T: IsA<glib::Object>>(builder: &gtk::Builder, name: &str) -> T {
                builder
                    .object::<T>(name)
                    .unwrap_or_else(|| panic!("Could not find `{name}` object in details pane"))
            }

            let _ = self
                .utilization
                .set(get(&sidebar_content_builder, "utilization"));
            let _ = self
                .box_memory
                .set(get(&sidebar_content_builder, "box_memory"));
            let _ = self
                .memory_used
                .set(get(&sidebar_content_builder, "memory_used"));
            let _ = self
                .box_clock_speed
                .set(get(&sidebar_content_builder, "box_clock_speed"));
            let _ = self
                .clock_speed
                .set(get(&sidebar_content_builder, "clock_speed"));
            let _ = self
                .box_power_state
                .set(get(&sidebar_content_builder, "box_power_state"));
            let _ = self
                .power_state
                .set(get(&sidebar_content_builder, "power_state"));
            let _ = self.driver.set(get(&sidebar_content_builder, "driver"));
            let _ = self
                .box_pci_slot
                .set(get(&sidebar_content_builder, "box_pci_slot"));
            let _ = self.pci_slot.set(get(&sidebar_content_builder, "pci_slot"));
        }
    }

    impl WidgetImpl for PerformancePageNpu {}

    impl BoxImpl for PerformancePageNpu {}
}

fn clock_speed_text(current_mhz: u32, max_mhz: Option<u32>) -> String {
    let hertz = |mhz: u32| crate::to_human_readable_nice(mhz as f32 * 1_000_000., &DataType::Hertz);

    match max_mhz {
        Some(max_mhz) => format!("{} / {}", hertz(current_mhz), hertz(max_mhz)),
        None => hertz(current_mhz),
    }
}

fn power_state_label(power_state: PowerState) -> String {
    match power_state {
        PowerState::Unknown => pi18n("NPU power state", "Unknown"),
        PowerState::Active => pi18n("NPU power state", "Active"),
        PowerState::Suspending => pi18n("NPU power state", "Suspending"),
        PowerState::Suspended => pi18n("NPU power state", "Suspended"),
        PowerState::Resuming => pi18n("NPU power state", "Resuming"),
        PowerState::Error => pi18n("NPU power state", "Error"),
        PowerState::Unsupported => pi18n("NPU power state", "Unsupported"),
    }
}

glib::wrapper! {
    pub struct PerformancePageNpu(ObjectSubclass<imp::PerformancePageNpu>)
        @extends gtk::Box, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::ConstraintTarget, gtk::Accessible,
            gtk::Buildable;
}

impl PageExt for PerformancePageNpu {
    fn infobar_collapsed(&self) {
        if let Some(ic) = self.imp().infobar_content.get() {
            ic.set_margin_top(10);
        }
    }

    fn infobar_uncollapsed(&self) {
        if let Some(ic) = self.imp().infobar_content.get() {
            ic.set_margin_top(65);
        }
    }
}

impl PerformancePageNpu {
    pub fn new(name: &str, settings: &gio::Settings) -> Self {
        let this: Self = glib::Object::builder().property("name", name).build();

        fn update_refresh_rate_sensitive_labels(
            this: &PerformancePageNpu,
            settings: &gio::Settings,
        ) {
            let data_points = settings.int("performance-page-data-points") as u32;
            let delay = settings.uint64("app-update-interval-u64");
            let graph_max_duration =
                (((delay as f64) * INTERVAL_STEP) * (data_points as f64)).round() as u32;

            this.imp()
                .usage_graph_max_duration
                .set_text(&to_short_human_readable_time(graph_max_duration));
        }
        update_refresh_rate_sensitive_labels(&this, settings);

        settings.connect_changed(Some("performance-page-data-points"), {
            let this = this.downgrade();
            move |settings, _| {
                if let Some(this) = this.upgrade() {
                    update_refresh_rate_sensitive_labels(&this, settings);
                }
            }
        });

        settings.connect_changed(Some("app-update-interval-u64"), {
            let this = this.downgrade();
            move |settings, _| {
                if let Some(this) = this.upgrade() {
                    update_refresh_rate_sensitive_labels(&this, settings);
                }
            }
        });

        this.imp().usage_graph.add_dataset(DatasetGroup::new());
        this.imp().usage_graph.connect_to_settings(settings);

        this
    }

    pub fn set_static_information(&self, npu: &Npu) -> bool {
        imp::PerformancePageNpu::set_static_information(self, npu)
    }

    pub fn update_readings(&self, npu: &Npu, index: Option<usize>) -> bool {
        imp::PerformancePageNpu::update_readings(self, npu, index)
    }

    pub fn update_animations(&self, ticks: AnimationFrame) -> bool {
        imp::PerformancePageNpu::update_animations(self, ticks)
    }
}
