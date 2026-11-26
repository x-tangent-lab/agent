//! Runs the examples that the README gives as files, with the command of
//! this crate and a stand-in for the program of Claude Code.

use std::path::Path;

use test_support::readme;

#[test]
fn the_commands_of_the_readme_print_what_it_shows() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("readme");
    let command = Path::new(env!("CARGO_BIN_EXE_agent"));
    let claude = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stand-in/claude");
    let programs = [command, claude.as_path()];
    if let Err(difference) = readme::check(include_str!("../README.md"), &folder, &programs) {
        panic!("{difference}");
    }
}
