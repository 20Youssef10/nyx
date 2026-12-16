//! Batch 9 `--profile` residual: global `--profile <name>` (and the
//! `NYX_PROFILE` default) select `~/.nyx/profiles/<name>.toml` for
//! config get/set and `~/.nyx/profiles/<name>/nyx.db` as the db
//! default. Each run is a fresh subprocess with its own HOME, so no
//! env races with other tests.

use std::path::PathBuf;
use std::process::Command;

fn temp_home(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("nyx-profile-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(
    home: &PathBuf,
    profile_flag: Option<&str>,
    env_profile: Option<&str>,
    args: &[&str],
) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nyx"));
    if let Some(p) = profile_flag {
        cmd.arg("--profile").arg(p);
    }
    cmd.args(args)
        .env("HOME", home)
        .env_remove("NYX_DB")
        .env_remove("NYX_CONFIG");
    match env_profile {
        Some(p) => {
            cmd.env("NYX_PROFILE", p);
        }
        None => {
            cmd.env_remove("NYX_PROFILE");
        }
    }
    let out = cmd.output().expect("spawn nyx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn profile_flag_and_env_honoured() {
    let home = temp_home("main");

    // NYX_PROFILE env selects profile config + db defaults.
    let (code, out, err) = run(&home, None, Some("work"), &["config", "profile"]);
    assert_eq!(code, 0, "config profile failed: {err}");
    assert!(
        out.contains("profiles/work.toml"),
        "profile config path missing: {out}"
    );
    assert!(
        out.contains("profiles/work/nyx.db"),
        "profile db default missing: {out}"
    );

    // --profile flag: set under the profile, read back via env.
    let (code, out, err) = run(
        &home,
        Some("work"),
        None,
        &["config", "set", "db", "/tmp/profile-test.db"],
    );
    assert_eq!(code, 0, "config set failed: {err} {out}");
    assert!(out.contains("profiles/work.toml"), "set path: {out}");

    let (code, out, err) = run(&home, None, Some("work"), &["config", "get", "db"]);
    assert_eq!(code, 0, "config get failed: {err}");
    assert_eq!(out.trim(), "/tmp/profile-test.db");

    // Without any profile the default config is untouched.
    let (code, out, err) = run(&home, None, None, &["config", "get", "db"]);
    assert_eq!(code, 0, "config get (default) failed: {err}");
    assert!(
        out.contains("(unset)"),
        "default config leaked profile: {out}"
    );

    // Invalid names are usage errors (numeric exit 2), never path
    // components.
    let (code, _out, err) = run(&home, Some("../evil"), None, &["config", "get"]);
    assert_eq!(code, 2, "invalid profile must exit 2, stderr: {err}");
    assert!(err.contains("invalid --profile"), "stderr: {err}");
}
