// SPDX-License-Identifier: Apache-2.0
//! A project taken out of the workspace goes to the waste basket, not away for good.

#[test]
fn a_removed_project_lies_in_the_waste_basket() {
    let base = std::env::temp_dir().join(format!("pcbcraft-remove-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (home, ws) = (base.join("home"), base.join("ws"));
    std::fs::create_dir_all(home.join(".Trash")).unwrap();
    std::fs::create_dir_all(ws.join("koe/kicad")).unwrap();
    std::fs::write(ws.join("koe/kicad/koe.kicad_pcb"), "(kicad_pcb)").unwrap();
    // The only test in this file: the variables are not read by another at the same time.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PCBCRAFT_HOME", &ws);
    }
    // Not a project of the workspace: refused.
    assert!(pcbcraft::workspace::remove_project(&ws.join("koe/kicad")).is_err());
    assert!(pcbcraft::workspace::remove_project(&base).is_err());
    let to = pcbcraft::workspace::remove_project(&ws.join("koe")).unwrap();
    assert!(!ws.join("koe").exists());
    assert!(to.starts_with(home.join(".Trash")) && to.join("kicad/koe.kicad_pcb").exists(), "{}", to.display());
    // A second of the same name lies beside the first.
    std::fs::create_dir_all(ws.join("koe")).unwrap();
    let second = pcbcraft::workspace::remove_project(&ws.join("koe")).unwrap();
    assert!(second != to && second.exists());
    let _ = std::fs::remove_dir_all(&base);
}
