//! Compile platform-native resources and bridges using already-selected native tools.
use std::{env, path::PathBuf, process::Command};

fn main() {
    for path in ["assets/app.rc", "assets/app.manifest", "assets/dicta.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => build_windows(),
        Ok("macos") => build_macos(),
        _ => {}
    }
}

fn build_windows() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let resource = out.join(if gnu { "app.o" } else { "app.res" });
    let status = if gnu {
        Command::new("x86_64-w64-mingw32-windres")
            .args(["-i", "assets/app.rc", "-O", "coff", "-o"])
            .arg(&resource)
            .status()
    } else {
        let mut compiler = PathBuf::from("rc.exe");
        if Command::new(&compiler).arg("/?").output().is_err() {
            let kits =
                PathBuf::from(env::var_os("ProgramFiles(x86)").expect("Windows SDK directory"))
                    .join("Windows Kits/10/bin");
            let mut candidates: Vec<_> = std::fs::read_dir(kits)
                .expect("Windows SDK")
                .filter_map(Result::ok)
                .map(|entry| entry.path().join("x64/rc.exe"))
                .filter(|path| path.is_file())
                .collect();
            candidates.sort();
            compiler = candidates.pop().expect("Windows SDK resource compiler");
        }
        Command::new(compiler)
            .arg("/nologo")
            .arg("/fo")
            .arg(&resource)
            .arg("assets/app.rc")
            .status()
    }
    .expect("Resource compiler unavailable; run scripts/build-native.ps1 first");
    assert!(status.success(), "Windows resource compilation failed");
    println!("cargo:rustc-link-arg={}", resource.display());
}

fn build_macos() {
    for path in [
        "native/platform/macos/bridge.h",
        "native/platform/macos/bridge.m",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let obj = out.join("bridge.o");
    let archive = out.join("libdicta_macos.a");

    let mut clang = Command::new("clang");
    clang.args([
        "-c",
        "-fobjc-arc",
        "-Os",
        "-Wall",
        "-Wextra",
        "-Werror=implicit-function-declaration",
        "-mmacosx-version-min=11.0",
    ]);
    match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => {
            clang.args(["-arch", "arm64"]);
        }
        Ok("x86_64") => {
            clang.args(["-arch", "x86_64"]);
        }
        _ => {}
    }
    let status = clang
        .arg("native/platform/macos/bridge.m")
        .arg("-o")
        .arg(&obj)
        .status()
        .expect("clang unavailable; install Xcode Command Line Tools");
    assert!(status.success(), "macOS bridge compilation failed");

    let status = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&obj)
        .status()
        .expect("ar unavailable; install Xcode Command Line Tools");
    assert!(status.success(), "macOS bridge archiving failed");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=dicta_macos");
    println!("cargo:rustc-link-lib=framework=Cocoa");
    println!("cargo:rustc-link-lib=framework=Carbon");
    println!("cargo:rustc-link-lib=framework=ApplicationServices");
}
