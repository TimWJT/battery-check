// Embeds the icon, the manifest and the version info. The version comes from Cargo.toml only,
// so there is one place to change it before tagging a release.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/");
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts = ver.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let (a, b, c) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    let rc = format!(
        r#"#include <winver.h>
1 ICON "{dir}/assets/app.ico"
1 24 "{dir}/assets/app.manifest"
VS_VERSION_INFO VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS VOS_NT_WINDOWS32
FILETYPE VFT_APP
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "TimWJT"
      VALUE "FileDescription", "Battery Check"
      VALUE "FileVersion", "{ver}"
      VALUE "InternalName", "BatteryCheck"
      VALUE "LegalCopyright", "PolyForm Noncommercial 1.0.0"
      VALUE "OriginalFilename", "BatteryCheck.exe"
      VALUE "ProductName", "Battery Check"
      VALUE "ProductVersion", "{ver}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.rc");
    std::fs::write(&out, rc).unwrap();
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    embed_resource::compile(&out, embed_resource::NONE).manifest_required().unwrap();
    // Load Windows DLLs only from System32, never from the exe's folder.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}
