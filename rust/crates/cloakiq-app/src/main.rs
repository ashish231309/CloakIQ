//! The CloakIQ interface.
//!
//! Milestone 0: there is no interface yet. The toolkit (iced or Slint) has
//! not been chosen, and everything behind the interface lives in the other
//! crates of the workspace.

use cloakiq_core::VERSION;

fn main() {
    println!("CloakIQ {VERSION} - Rust workspace, milestone 0");
    println!("There is no interface yet: the toolkit is not chosen.");
    println!("The command-line build is `cloakiq` (cloakiq-cli).");
}
