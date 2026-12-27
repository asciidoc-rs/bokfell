//! `bokfell build --log-failure-level`: whether warnings fail the build.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// A site of one page, with a navigation file.
fn fixture(tag: &str, nav: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bokfell-faillevel-{tag}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    write(
        &dir.join("bokfell.yml"),
        "site:\n  title: T\ncontent:\n  sources:\n    - path: docs\n",
    );
    write(
        &dir.join("docs/antora.yml"),
        "name: demo\nversion: ~\nnav:\n- modules/ROOT/nav.adoc\n",
    );
    write(&dir.join("docs/modules/ROOT/nav.adoc"), nav);
    write(
        &dir.join("docs/modules/ROOT/pages/index.adoc"),
        &format!("= Demo\n\n{body}\n"),
    );
    dir
}

/// Runs `bokfell build` in `dir`: the exit code and stderr.
fn build(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_bokfell"))
        .args(["build", "--out", "site"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run bokfell");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn warnings_fail_the_build_only_on_request() {
    let dir = fixture(
        "warnings",
        "* xref:index.adoc[]\n* xref:nav-gone.adoc[Gone]\n",
        "See xref:page-gone.adoc[].\n\ninclude::partial$include-gone.adoc[]",
    );

    for args in [&[][..], &["--log-failure-level=error"]] {
        let (code, stderr) = build(&dir, args);
        assert_eq!(code, Some(0), "{args:?}: {stderr}");
        assert!(stderr.contains("warning: "), "{args:?}: {stderr}");
    }

    std::fs::remove_dir_all(dir.join("site")).unwrap();
    let (code, stderr) = build(&dir, &["--log-failure-level=warn"]);
    assert_eq!(code, Some(1), "{stderr}");

    // Every warning is reported, not only the first, and the site is still
    // written.
    for target in ["nav-gone.adoc", "page-gone.adoc", "include-gone.adoc"] {
        assert!(
            stderr
                .lines()
                .any(|l| l.starts_with("warning: ") && l.contains(target)),
            "{target}: {stderr}"
        );
    }
    let reported = stderr
        .lines()
        .filter(|l| l.starts_with("warning: "))
        .count();
    assert!(
        stderr.contains(&format!("Error: {reported} warning(s) reported")),
        "{stderr}"
    );
    assert!(dir.join("site/demo/index.html").is_file());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_site_without_warnings_passes_at_every_level() {
    let dir = fixture("clean", "* xref:index.adoc[]\n", "All is well.");

    for args in [
        &[][..],
        &["--log-failure-level=error"],
        &["--log-failure-level=warn"],
    ] {
        let (code, stderr) = build(&dir, args);
        assert_eq!(code, Some(0), "{args:?}: {stderr}");
        assert!(!stderr.contains("warning: "), "{args:?}: {stderr}");
    }

    std::fs::remove_dir_all(&dir).ok();
}

/// The warnings `build` raises itself count too, not only the ones that
/// come from rendering.
#[test]
fn a_skipped_generated_page_counts_as_a_warning() {
    let dir = fixture("generated", "* xref:index.adoc[]\n", "All is well.");

    // A versionless ROOT component publishes at the dashboard's URL.
    write(
        &dir.join("docs/antora.yml"),
        "name: ROOT\nversion: ~\nnav:\n- modules/ROOT/nav.adoc\n",
    );
    write(
        &dir.join("docs/modules/ROOT/pages/coverage.adoc"),
        "= Coverage\n\nAuthored.\n",
    );

    let (code, stderr) = build(&dir, &["--log-failure-level=warn"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("warning: skipping the generated coverage dashboard"),
        "{stderr}"
    );

    std::fs::remove_dir_all(&dir).ok();
}
