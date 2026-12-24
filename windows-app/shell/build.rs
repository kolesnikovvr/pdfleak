// Compiles app.rc (icon, version, manifest) with the Windows SDK's rc.exe, given in the RC
// environment variable by ../build.py. The linker takes the .res file as it is.
use std::{env, path::PathBuf, process::Command};

fn main() {
    for file in [
        "app.rc",
        "app.manifest",
        "app.ico",
        "../web",
        "../../src",
        "../../docs/example.pdf",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=RC");
    let rc = env::var("RC")
        .expect("set RC to rc.exe from the Windows SDK, or run ../build.py --compile");
    let res = PathBuf::from(env::var("OUT_DIR").unwrap()).join("app.res");
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("app.rc")
        .status()
        .expect("rc.exe did not start");
    assert!(status.success(), "rc.exe failed");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
