//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    println!("cargo:rerun-if-changed=res");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    let host_os = std::env::consts::OS;
    let target = std::env::var("TARGET").unwrap_or_default();
    let has_rc = std::env::var_os("RC").is_some() || std::env::var_os("WINDRES").is_some();
    if host_os != "windows" && !has_rc {
        // Avoid spurious windres failures when cross-checking from Linux/macOS without RC configured.
        println!("cargo:warning=skipping Windows resource embedding while cross-compiling for {target} (set RC/WINDRES to enable)");
        return;
    }
    let mut r = winresource::WindowsResource::new();
    r.set_icon("res/smooth.ico")
        .set_manifest_file("res/smooth.manifest")
        .set("ProductName", "Smooth")
        .set("FileDescription", "Smooth Next Desktop Shell")
        .set("LegalCopyright", "Smooth contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        // The program works without it, for those who build without the resource compiler.
        println!("cargo:warning=no icon: {e}");
    }
}
