use atlas_bridge_core::outbox::{Outbox, Report};
use std::cell::Cell;
use std::process::Command;

fn python() -> std::ffi::OsString {
    std::env::var_os("PYTHON").unwrap_or_else(|| "python".into())
}

#[test]
fn outbox_validation_idempotency_and_backoff() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-outbox-")
        .tempdir()
        .unwrap();
    let box_a = Outbox::open(&dir.path().join("private"), "alpha", Some(true)).unwrap();
    let now = 1_767_225_600i64;

    assert!(
        box_a
            .add("bad", "r1", "daily", "completed", now, now)
            .is_err()
    );
    assert!(
        box_a
            .add("atlas", "  ", "daily", "completed", now, now)
            .is_err()
    );
    assert!(
        box_a
            .add("atlas", "r1", "Bad-Cat", "completed", now, now)
            .is_err()
    );
    assert!(
        box_a
            .add("atlas", "r1", "daily", "pending", now, now)
            .is_err()
    );
    assert!(
        box_a
            .add("atlas", "r1", "daily", "completed", 0, now)
            .is_err()
    );
    assert!(
        box_a
            .add("atlas", "r1", "daily", "completed", now + 301, now)
            .is_err()
    );

    let id1 = box_a
        .add("atlas", "run-1", "daily_check", "blocked", now, now)
        .unwrap();
    let id1_retry = box_a
        .add("atlas", "run-1", "daily_check", "blocked", now, now)
        .unwrap();
    assert_eq!(id1, id1_retry);
    assert!(
        box_a
            .add("atlas", "run-1", "daily_check", "completed", now, now)
            .is_err()
    );
    assert_eq!(box_a.pending().unwrap(), 1);

    let clock = Cell::new(now);
    let mut seen: Vec<Report> = Vec::new();
    // First attempt fails -> backoff of 30s (attempts=1 => 30 * 2^0 = 30).
    let sent = box_a
        .flush(
            |report| {
                seen.push(report.clone());
                false
            },
            8,
            || clock.get(),
        )
        .unwrap();
    assert_eq!(sent, 0);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].status, "failed");
    assert_eq!(seen[0].task, "daily_check (blocked)");
    assert_eq!(seen[0].scope, "daily_check");
    assert_eq!(seen[0].requested_by, "atlas");

    // Not due yet at +29s.
    clock.set(now + 29);
    assert_eq!(box_a.flush(|_| true, 8, || clock.get()).unwrap(), 0);

    // Due at +30s -> succeeds.
    clock.set(now + 30);
    assert_eq!(box_a.flush(|_| true, 8, || clock.get()).unwrap(), 1);
    assert_eq!(box_a.pending().unwrap(), 0);
}

#[test]
fn outbox_interoperates_with_python_sqlite_queue() {
    let dir = tempfile::Builder::new()
        .prefix("atlas-outbox-py-")
        .tempdir()
        .unwrap();
    let now = 1_767_225_600i64;
    let rust_box = Outbox::open(&dir.path().join("private"), "alpha", Some(false)).unwrap();
    let rust_id = rust_box
        .add(
            "telegram",
            "shared-run-42",
            "summary",
            "completed",
            now,
            now,
        )
        .unwrap();

    // Read Rust's entry via Python and add a Python entry into the same SQLite DB.
    let script = r#"
import json, pathlib, sys
sys.path.insert(0, str(pathlib.Path("..").resolve() / "src"))
from atlas_bridge.agent_outbox import Queue

d, now = sys.argv[1], int(sys.argv[2])
q = Queue(d, "alpha", clock=lambda: float(now), blocked_as_failed=False)
assert q.pending() == 1
seen = []
def pub(ev):
    seen.append(ev)
    return False
assert q.flush(pub, limit=4) == 0
py_id = q.add("manual", "py-run-9", "audit", "completed", now)
print(json.dumps({"rust_seen": seen[0], "py_id": py_id}))
"#;
    let out = Command::new(python())
        .args([
            "-I",
            "-B",
            "-c",
            script,
            dir.path().join("private").to_str().unwrap(),
            &now.to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "python failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["rust_seen"]["task_id"], rust_id);
    let py_id = parsed["py_id"].as_str().unwrap();

    // Rust picks up Python's entry immediately.
    let mut got = Vec::new();
    let sent = rust_box
        .flush(
            |report| {
                got.push(report.task_id.clone());
                true
            },
            4,
            || now,
        )
        .unwrap();
    assert_eq!(sent, 1);
    assert_eq!(got, vec![py_id.to_owned()]);
    // Only the failed-once Rust entry remains pending until due at now + 30.
    assert_eq!(rust_box.pending().unwrap(), 1);
}

#[cfg(unix)]
#[test]
fn outbox_rejects_symlinks_and_open_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::Builder::new()
        .prefix("atlas-outbox-sec-")
        .tempdir()
        .unwrap();
    let open_dir = dir.path().join("open");
    std::fs::create_dir(&open_dir).unwrap();
    std::fs::set_permissions(&open_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Outbox::open(&open_dir, "alpha", Some(false)).is_err());

    let priv_dir = dir.path().join("priv");
    std::fs::create_dir(&priv_dir).unwrap();
    std::fs::set_permissions(&priv_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let target = dir.path().join("other.db");
    std::fs::write(&target, b"").unwrap();
    symlink(&target, priv_dir.join("alpha.db")).unwrap();
    assert!(Outbox::open(&priv_dir, "alpha", Some(false)).is_err());
}
