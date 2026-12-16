/* table_view/columns/cpu.rs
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

use std::cmp::Ordering;

use gtk::glib;
use gtk::prelude::*;

use super::{compare_column_entries_by, set_label_zero, sort_order, LabelCell};
use crate::label_cell_factory;

pub fn list_item_factory() -> gtk::SignalListItemFactory {
    label_cell_factory!("cpu-usage", label_formatter)
}

pub fn sorter(column_view: &gtk::ColumnView) -> impl IsA<gtk::Sorter> {
    let column_view = column_view.downgrade();
    gtk::CustomSorter::new(move |lhs, rhs| {
        let Some(column_view) = column_view.upgrade() else {
            return Ordering::Equal.into();
        };

        compare_column_entries_by(lhs, rhs, sort_order(&column_view), |lhs, rhs| {
            let lhs = lhs.cpu_usage();
            let rhs = rhs.cpu_usage();

            lhs.partial_cmp(&rhs).unwrap_or(Ordering::Equal)
        })
        .into()
    })
}

pub fn label_formatter(label: &LabelCell, value: glib::Value) {
    let cpu_usage: f32 = value.get().unwrap();
    label.set_label(&format_cpu(cpu_usage));
    set_label_zero(label, cpu_usage);
}

fn format_cpu(percent: f32) -> String {
    if !percent.is_finite() || percent < 0.0 {
        String::new()
    } else if percent > 0.0 && percent < 0.1 {
        "<0.1%".to_string()
    } else if percent > 0.0 && percent < 100.0 {
        format!("{percent:.1}%")
    } else {
        crate::percent_or_na(percent)
    }
}

#[test]
fn distinguish_low_cpu_usage_from_idle() {
    assert_eq!(format_cpu(-1.0), "");
    assert_eq!(format_cpu(f32::NAN), "");
    assert_eq!(format_cpu(0.0), "0%");
    assert_eq!(format_cpu(0.003), "<0.1%");
    assert_eq!(format_cpu(0.25), "0.2%");
    assert_eq!(format_cpu(170.0), "170%");
}
