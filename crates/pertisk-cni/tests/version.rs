use std::process::Command;

#[test]
fn cni_version_prints_supported_versions() {
    let bin = env!("CARGO_BIN_EXE_pertisk-cni");
    let output = Command::new(bin)
        .env("CNI_COMMAND", "VERSION")
        .output()
        .expect("run pertisk-cni");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("supportedVersions"));
    assert!(stdout.contains("1.0.0"));
    assert!(stdout.contains("1.1.0"));
}
