// SPDX-FileCopyrightText: 2026 Igor Santos
// SPDX-License-Identifier: Apache-2.0

//! `pbtop`: the standalone Agent Budget Dashboard, the same code as
//! `playbook usage`.

use playbook_common::root_move::{move_root, notice};

fn main() {
    // The standalone archive never runs `playbook`, so it moves the root too.
    let home = playbook_common::session::home_dir();
    if let Some(line) = notice(&home, &move_root(&home)) {
        eprintln!("{line}");
    }
    playbook_telemetry::cli::main();
}
