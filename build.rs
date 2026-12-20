use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let file = output.join("app.res");
    let version = env!("CARGO_PKG_VERSION");
    let numbers = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ];
    let manifest = include_str!("assets/app.manifest.in").replace("@VERSION@", &numbers.join("."));
    std::fs::write(output.join("app.manifest"), manifest).expect("Write application manifest");
    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg(format!("/dVERSION_NUM={}", numbers.join(",")))
        .arg(format!("/dVERSION_TEXT=\"{version}\""))
        .arg("/i")
        .arg(output)
        .arg("/fo")
        .arg(&file)
        .arg("assets/app.rc")
        .status()
        .expect("Windows SDK resource compiler (rc.exe)");
    assert!(status.success(), "Windows resource compilation failed");
    println!("cargo:rustc-link-arg-bins={}", file.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    if env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
    }
}
