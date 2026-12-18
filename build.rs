use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=qt/bridge.cpp");
    println!("cargo:rerun-if-changed=qt/bridge.h");
    println!("cargo:rerun-if-changed=qt/mainwindow.ui");
    println!("cargo:rerun-if-env-changed=PATH");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let ui_header = out_dir.join("ui_mainwindow.h");

    let uic = find_qt_tool(&["uic-qt6", "uic"]).unwrap_or_else(|| {
        panic!(
            "Could not find Qt6 `uic` (or `uic-qt6`).\n\
             Install Qt6 development tools and try again:\n\
             - Fedora/RHEL: sudo dnf install qt6-qtbase-devel\n\
             - Debian/Ubuntu: sudo apt install qt6-base-dev qt6-base-dev-tools\n\
             - Arch: sudo pacman -S qt6-base\n\
             After installing, a plain `cargo build` should work without modifying PATH."
        )
    });

    // Locate moc as well so the build script is ready for Q_OBJECT/moc-based Qt code
    // and to validate the Qt6 development tools are present across distros.
    let _moc = find_qt_tool(&["moc-qt6", "moc"]);

    // Generate ui_mainwindow.h from the Qt Designer .ui file.
    let status = Command::new(&uic)
        .arg("-o")
        .arg(&ui_header)
        .arg("qt/mainwindow.ui")
        .status()
        .unwrap_or_else(|e| panic!("Failed to run {}: {e}", uic.display()));
    if !status.success() {
        panic!("{} failed to generate {}", uic.display(), ui_header.display());
    }

    let qt6 = pkg_config::Config::new()
        .atleast_version("6.0")
        .probe("Qt6Widgets")
        .unwrap_or_else(|e| {
            panic!(
                "Qt6Widgets (pkg-config package `Qt6Widgets`) is required to build the GUI: {e}\n\
                 Install Qt6 development packages:\n\
                 - Fedora/RHEL: sudo dnf install qt6-qtbase-devel\n\
                 - Debian/Ubuntu: sudo apt install qt6-base-dev\n\
                 - Arch: sudo pacman -S qt6-base"
            )
        });

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file("qt/bridge.cpp")
        .include(&out_dir)
        .flag_if_supported("-std=c++17")
        .flag_if_supported("-O2");

    for include in &qt6.include_paths {
        build.include(include);
    }
    // Qt headers sometimes include subdirs relative to the module root.
    for include in &qt6.include_paths {
        let qtwidgets = include.join("QtWidgets");
        if qtwidgets.exists() {
            build.include(&qtwidgets);
        }
        let qtcore = include.join("QtCore");
        if qtcore.exists() {
            build.include(&qtcore);
        }
        let qtgui = include.join("QtGui");
        if qtgui.exists() {
            build.include(&qtgui);
        }
    }

    // Propagate defines if pkg-config provided any.
    for (k, v) in &qt6.defines {
        if let Some(val) = v {
            build.define(k, val.as_str());
        } else {
            build.define(k, None);
        }
    }

    build.compile("marias_vfio_qt_bridge");

    // Link flags/libs from pkg-config.
    for lib_path in &qt6.link_paths {
        println!("cargo:rustc-link-search=native={}", lib_path.display());
    }
    for lib in &qt6.libs {
        println!("cargo:rustc-link-lib={}", lib);
    }
    // Some systems need explicit stdc++ link when using cc for C++.
    println!("cargo:rustc-link-lib=stdc++");
}

fn find_qt_tool(names: &[&str]) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    // 1) Ask pkg-config for Qt6 install locations (covers most distro layouts).
    for pkg in ["Qt6Core", "Qt6Widgets"] {
        // Common pkg-config variables that point at Qt's libexec/bin dirs.
        for key in ["libexecdir", "host_bins", "host_libexec", "bindir"] {
            if let Ok(val) = pkg_config::get_variable(pkg, key) {
                let base = PathBuf::from(val);
                push_tool_candidates(&mut candidates, &base, names);
                // Some distros report libexecdir as /usr/lib64/qt6; tools live in libexec/.
                push_tool_candidates(&mut candidates, &base.join("libexec"), names);
            }
        }

        if let Ok(lib) = pkg_config::Config::new()
            .atleast_version("6.0")
            .probe(pkg)
        {
            // Derive from include paths like /usr/include/qt6 -> /usr/lib64/qt6/libexec
            for inc in &lib.include_paths {
                if let Some(parent) = inc.parent() {
                    push_tool_candidates(&mut candidates, &parent.join("libexec"), names);
                    push_tool_candidates(&mut candidates, &parent.join("bin"), names);
                }
            }
        }
    }

    // 2) Common distro locations (Fedora/RHEL, Arch, Debian/Ubuntu multiarch).
    for base in [
        "/usr/lib64/qt6/libexec",
        "/usr/lib64/qt6/bin",
        "/usr/lib/qt6/libexec",
        "/usr/lib/qt6/bin",
        "/usr/lib/x86_64-linux-gnu/qt6/libexec",
        "/usr/lib/x86_64-linux-gnu/qt6/bin",
        "/usr/lib/aarch64-linux-gnu/qt6/libexec",
    ] {
        push_tool_candidates(&mut candidates, Path::new(base), names);
    }

    // 3) PATH lookup (uic-qt6/uic, moc-qt6/moc).
    for name in names {
        if let Some(p) = which(name) {
            candidates.push(p);
        }
    }

    candidates.into_iter().find(|p| is_executable_file(p))
}

fn push_tool_candidates(candidates: &mut Vec<PathBuf>, base: &Path, names: &[&str]) {
    for name in names {
        candidates.push(base.join(name));
    }
}

fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}
