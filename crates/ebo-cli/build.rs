use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ebo_mlx)");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=EBO_NATIVE_DISTRIBUTION");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var("EBO_NATIVE_DISTRIBUTION").as_deref() == Ok("1")
    {
        println!("cargo::rustc-link-arg-cdylib=-Wl,-install_name,@rpath/libebo_ffi.dylib");
    }
    if env::var("TARGET").as_deref() == Ok("aarch64-apple-darwin") {
        mlx();
    }
}

fn mlx() {
    for key in ["MLX_PREFIX", "CXX", "EBO_MLX"] {
        println!("cargo::rerun-if-env-changed={key}");
    }
    let required = match env::var("EBO_MLX").as_deref() {
        Ok("0") => return,
        Ok("1") => true,
        Err(_) | Ok("auto") => false,
        _ => panic!("expected EBO_MLX=auto, 0 or 1"),
    };
    let prefix = PathBuf::from(env::var_os("MLX_PREFIX").unwrap_or_else(|| "/opt/homebrew".into()));
    let library = prefix.join("lib/libmlx.dylib");
    for file in [
        prefix.join("include/mlx/mlx.h"),
        prefix.join("include/nlohmann/json.hpp"),
        library.clone(),
    ] {
        if !file.is_file() {
            assert!(!required, "MLX build requires {}", file.display());
            return;
        }
        println!("cargo::rerun-if-changed={}", file.display());
    }
    println!("cargo::rerun-if-changed=mlx");
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ebo_mlx.o");
    let status = Command::new(env::var_os("CXX").unwrap_or_else(|| "c++".into()))
        .args(["-std=c++20", "-O3", "-Wall", "-Wextra", "-isystem"])
        .arg(prefix.join("include"))
        .args(["-c", "mlx/bridge.cpp", "-o"])
        .arg(&object)
        .status()
        .expect("starting the MLX C++ compiler");
    assert!(status.success(), "compiling the MLX bridge failed");
    // Scope the bridge to the CLI. The FFI dylib and other binaries do not need MLX.
    println!("cargo::rustc-link-arg-bin=ebo={}", object.display());
    println!(
        "cargo::rustc-link-arg-bin=ebo=-Wl,-weak_library,{}",
        library.display()
    );
    println!(
        "cargo::rustc-link-arg-bin=ebo=-Wl,-rpath,{}",
        prefix.join("lib").display()
    );
    println!("cargo::rustc-link-arg-bin=ebo=-lc++");
    println!("cargo::rustc-cfg=ebo_mlx");
}
