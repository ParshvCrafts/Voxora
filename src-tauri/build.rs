fn main() {
    #[cfg(windows)]
    collect_vc_runtime();
    tauri_build::build()
}

/// Copies the Visual C++ runtime files the inference servers need out of Visual Studio (which every
/// Windows build machine has) into `binaries/vcrt`, where `tauri.windows.conf.json` bundles them.
#[cfg(windows)]
fn collect_vc_runtime() {
    use std::path::{Path, PathBuf};
    const DLLS: [&str; 4] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll", "vcomp140.dll"];
    let to = Path::new("binaries/vcrt");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=binaries/vcrt");
    if DLLS.iter().all(|d| to.join(d).exists()) {
        return;
    }
    std::fs::create_dir_all(to).expect("create binaries/vcrt");
    let vswhere = r"C:\Program Files (x86)\Microsoft Visual Studio\Installer\vswhere.exe";
    for dll in DLLS {
        let find = format!(r"VC\Redist\MSVC\*\x64\Microsoft.VC*\{dll}");
        let out = std::process::Command::new(vswhere)
            .args(["-products", "*", "-find", &find])
            .output()
            .expect("run vswhere (install Visual Studio Build Tools with C++)");
        let newest = String::from_utf8_lossy(&out.stdout).lines().map(PathBuf::from).max();
        let from =
            newest.unwrap_or_else(|| panic!("{dll} not found: install the Visual C++ redistributable component"));
        std::fs::copy(&from, to.join(dll)).unwrap_or_else(|e| panic!("copy {}: {e}", from.display()));
    }
}
