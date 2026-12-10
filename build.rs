//! Embeds the app icon and version info (Properties → Details) into the exe.
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if let Err(e) = embed() {
        // Never fail the build over an icon (e.g. no resource compiler installed).
        println!("cargo:warning=Could not embed the icon: {e}");
    }
}

fn embed() -> std::io::Result<()> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("assets").join("icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon.to_str().unwrap())
        .set("ProductName", "Disk Space Optimizer")
        .set("FileDescription", "Disk Space Optimizer")
        .set("CompanyName", "FayFuhrer")
        .set("LegalCopyright", "Copyright (c) 2026 FayFuhrer. MIT License.")
        .set("OriginalFilename", "disk-space-optimizer.exe");

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") {
        return res.compile(); // MSVC: rc.exe
    }
    // GNU: winresource passes the project folder to windres unquoted, which
    // breaks when the path has a space. Write the .rc and run windres ourselves.
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc = out.join("app.rc");
    let obj = out.join("app_res.o");
    res.write_resource_file(&rc)?;
    let windres = env::var("WINDRES").unwrap_or_else(|_| "windres".into());
    let status = Command::new(windres).args(["--target", "pe-x86-64", "-O", "coff"]).arg(&rc).arg("-o").arg(&obj).status()?;
    if !status.success() {
        return Err(std::io::Error::other("windres failed"));
    }
    println!("cargo:rustc-link-arg-bins={}", obj.display());
    Ok(())
}
