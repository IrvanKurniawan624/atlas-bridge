use std::{env, fs, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_atlas-bridge");

#[test]
fn standalone_and_compatibility_links() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str| {
        dir.path()
            .join(format!("{name}{}", env::consts::EXE_SUFFIX))
    };
    let binary = file("atlas-bridge");
    fs::copy(BIN, &binary).unwrap();
    let doctor = Command::new(&binary)
        .args(["connect", "doctor"])
        .output()
        .unwrap();
    assert!(doctor.status.success(), "{doctor:?}");
    assert!(String::from_utf8_lossy(&doctor.stdout).contains("Local echo passed"));
    for (alias, command) in [
        ("atlas-bridge-connect", "connect"),
        ("atlas-bridge-peer", "peer"),
        ("atlas-bridge-mcp", "mcp"),
    ] {
        let link = file(alias);
        fs::hard_link(&binary, &link).unwrap();
        let old = Command::new(&link).arg("--help").output().unwrap();
        let new = Command::new(&binary)
            .args([command, "--help"])
            .output()
            .unwrap();
        assert!(old.status.success() && new.status.success());
        assert_eq!(old.stdout, new.stdout);
    }
    assert!(
        Command::new(file("atlas-bridge-connect"))
            .arg("doctor")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !Command::new(binary)
            .arg("unknown")
            .output()
            .unwrap()
            .status
            .success()
    );
}
