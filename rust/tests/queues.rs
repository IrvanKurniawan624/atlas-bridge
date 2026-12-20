use std::process::Command;

#[test]
fn mixed_version_queues() {
    let status = Command::new(std::env::var_os("PYTHON").unwrap_or_else(|| "python".into()))
        .args([
            "-I",
            "-B",
            "tests/queues.py",
            env!("CARGO_BIN_EXE_atlas-bridge-endpoint"),
        ])
        .status()
        .unwrap();
    assert!(status.success());
}
