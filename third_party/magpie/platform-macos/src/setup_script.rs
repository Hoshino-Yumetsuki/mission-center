/* src/setup_script.rs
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

// macOS has no privileged magpie setup script.

use magpie_platform::setup_script::{RunResult, ScriptName};

pub struct SetupScript;

impl magpie_platform::setup_script::SetupScript for SetupScript {
    fn new() -> Self {
        Self
    }

    fn prepare(&self) -> Result<ScriptName, String> {
        Err("Setup script is not available on macOS".to_string())
    }

    fn run(&self, _revert: bool) -> RunResult {
        RunResult::Err("Setup script is not available on macOS".to_string())
    }

    fn open(&self) -> Result<(), String> {
        Err("Setup script is not available on macOS".to_string())
    }
}
