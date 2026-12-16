/// Which sources this program was built from, so that a running program can say so: the commit,
/// with `+` if tracked files differed from it when this script last ran.
fn build_id() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    };
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let changed =
        git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    println!(
        "cargo:rustc-env=ROADPILOT_BUILD={commit}{}",
        if changed { "+" } else { "" }
    );
    // Run again after a commit or checkout, and when sources change. A path that does not
    // exist would make the script run every time.
    for path in ["../.git/logs/HEAD", "../.git/index", "src", "../src"] {
        if std::path::Path::new(path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}

fn main() {
    build_id();
    let mut attributes = tauri_build::Attributes::new();
    if embeds_manifest_with_linker() {
        // tauri-build embeds its default application manifest (the Common Controls v6
        // dependency) into binaries only. Test executables then lack it, and the Windows loader
        // refuses to start them (STATUS_ENTRYPOINT_NOT_FOUND for TaskDialogIndirect). Embed the
        // same manifest through the linker instead, for every linked artifact including tests.
        // `windows-app-manifest.xml` is an unchanged copy of tauri-build's default.
        attributes = attributes
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        let manifest = std::env::current_dir()
            .expect("build script working directory")
            .join("windows-app-manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        // No UAC section: keep the manifest exactly as tauri-build would embed it.
        println!("cargo:rustc-link-arg=/MANIFESTUAC:NO");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}

/// The MSVC linker arguments above apply only to Windows MSVC targets.
fn embeds_manifest_with_linker() -> bool {
    std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
}
