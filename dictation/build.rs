use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=resource.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    let manifest = Path::new("app.manifest");
    let manifest = manifest.canonicalize().unwrap_or_else(|_| manifest.to_path_buf());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res = out.join("app.res");
    let rc = find_rc();
    let status = Command::new(&rc)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("resource.rc")
        .status()
        .unwrap_or_else(|e| panic!("не удалось запустить {}: {e}", rc.display()));
    if !status.success() {
        panic!("rc.exe не смог собрать ресурс иконки");
    }
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

fn find_rc() -> PathBuf {
    if let Ok(path) = env::var("RC") {
        return PathBuf::from(path);
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(&kits) {
        let mut versions: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        versions.sort();
        for version in versions.into_iter().rev() {
            for arch in ["x64", "x86", "arm64"] {
                let candidate = version.join(arch).join("rc.exe");
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    PathBuf::from("rc.exe")
}
