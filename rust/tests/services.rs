use std::{path::Path, process::Command};
#[test]
fn offline_services() {
    let bins = Path::new(env!("CARGO_BIN_EXE_atlas-bridge-mcp"))
        .parent()
        .unwrap();
    let status = Command::new(std::env::var_os("PYTHON").unwrap_or_else(|| "python".into()))
        .args(["-I", "-B", "tests/services.py"])
        .arg(bins)
        .status()
        .unwrap();
    assert!(status.success());
}
