use std::process::Command;

fn main() {
    // The build shown under the app's name: the commit, with a + when the tree had changes in it,
    // and when it was built.
    let run = |cmd: &str, args: &[&str]| Command::new(cmd).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    let commit = run("git", &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let dirty = run("git", &["status", "--porcelain"]).is_some_and(|s| !s.is_empty());
    let when = run("date", &["+%Y-%m-%d %H:%M"]).unwrap_or_default();
    println!("cargo:rustc-env=PCBCRAFT_BUILD={commit}{} · {when}", if dirty { "+" } else { "" });
    for p in ["../dist", "../../engine/src", "../../.git/HEAD", "../../.git/refs/heads"] {
        println!("cargo:rerun-if-changed={p}");
    }
    tauri_build::build()
}
