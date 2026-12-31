use std::process::Command;

#[test]
fn prompt_prints_the_rulebook_and_build_validates() {
    let bin = env!("CARGO_BIN_EXE_navigator-graph");
    let prompt = Command::new(bin).arg("prompt").output().unwrap();
    assert!(prompt.status.success());
    let text = String::from_utf8(prompt.stdout).unwrap();
    assert!(text.contains("Choice, not a yes/no node"));
    assert!(text.contains("Offline reference builder"));

    let inventory =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../eval/inventory.json");
    let out = std::env::temp_dir().join(format!("navigator-graph-{}.json", std::process::id()));
    let built = Command::new(bin)
        .args(["build", "--inventory"])
        .arg(&inventory)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let checked = Command::new(bin)
        .args(["validate", "--inventory"])
        .arg(&inventory)
        .arg("--graph")
        .arg(&out)
        .arg("--mode")
        .arg("strict")
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&out);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
}
