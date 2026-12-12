//! Records the git commit the core was built from (REQUIREMENTS R-PLAT-06), so development
//! builds can be told apart. Builds outside a git checkout simply have no commit.

use std::process::Command;

fn main() {
    let sha = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(sha) = sha {
        println!("cargo:rustc-env=PLUNGLE_GIT_SHA={sha}");
    }
    // Rebuild when the checked-out commit changes.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/heads");
}
