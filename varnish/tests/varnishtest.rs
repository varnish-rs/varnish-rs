use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::fs;
use std::path::{Path, PathBuf};

use varnish::varnishtest::{run_all_tests, run_one_test};

/// A directory holding a fake vmod and one failing test per name.
fn failing_tests(dir_name: &str, vtc_names: &[&str]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir_name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{DLL_PREFIX}fake{DLL_SUFFIX}")), "").unwrap();
    for name in vtc_names {
        fs::write(dir.join(name), "varnishtest \"fails\"\nshell \"exit 1\"\n").unwrap();
    }
    dir
}

fn run_all(dir: &Path) -> String {
    let glob = dir.join("*.vtc");
    run_all_tests(
        dir.to_str().unwrap(),
        "fake",
        glob.to_str().unwrap(),
        "10s",
        false,
    )
    .unwrap_err()
}

#[test]
fn hyphenated_package_name() {
    let dir = failing_tests("hyphenated_package_name", &["a.vtc"]);
    let err =
        run_one_test("/nonexistent", "vmod-foo", &dir.join("a.vtc"), "10s", false).unwrap_err();
    assert!(err.contains("vmod_foo"), "{err}");
}

#[test]
fn one_failure_is_reported() {
    let dir = failing_tests("one_failure_is_reported", &["a.vtc"]);
    let err = run_all(&dir);
    assert!(err.contains("a.vtc"), "{err:?}");
}

#[test]
fn failures_are_on_separate_lines() {
    let dir = failing_tests("failures_are_on_separate_lines", &["a.vtc", "b.vtc"]);
    let err = run_all(&dir);
    assert!(err.starts_with("2 tests failed:\n"), "{err:?}");
    let b = dir.join("b.vtc").display().to_string();
    assert!(err.lines().any(|line| line.starts_with(&b)), "{err:?}");
}
