//! The app's one promise: it never changes your PC. These tests scan the source (and the
//! `windows` crate features it turns on) for anything that could write power settings, the
//! registry, files or WMI, or run commands. They live outside src/ so the forbidden names
//! below don't trip the scan.

use std::fs;
use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    // Power settings and power state.
    "PowerWrite", "PowerSetActive", "PowerApply", "PowerDelete", "PowerDuplicate", "PowerImport",
    "PowerCreate", "PowerRestore", "PowerReplace", "PowerSettingAccessCheck", "PowerSetActiveOverlayScheme",
    "PowerSetRequest", "PowerCreateRequest", "SetSuspendState", "SetThreadExecutionState",
    "SetSystemPowerState", "CallNtPowerInformation", "powercfg",
    // Registry writes and write access.
    "RegSetValue", "RegSetKeyValue", "RegCreateKey", "RegDeleteKey", "RegDeleteValue", "RegDeleteTree",
    "RegCopyTree", "RegRestoreKey", "RegSaveKey", "RegLoadKey", "RegReplaceKey", "RegRenameKey",
    "RegFlushKey", "KEY_WRITE", "KEY_SET_VALUE", "KEY_CREATE_SUB_KEY", "KEY_ALL_ACCESS", "SHSetValue",
    "SHRegSet", "SHDeleteKey", "SHDeleteValue", "WritePrivateProfile", "WriteProfile",
    // WMI changes (only SELECT queries are allowed).
    "ExecMethod", "PutInstance", "DeleteInstance", "PutClass", "DeleteClass", "WmiSetBrightness",
    // Files and devices.
    "fs::write", "fs::create_dir", "fs::remove", "fs::rename", "fs::copy", "fs::hard_link",
    "fs::set_permissions", "File::create", "File::options", "OpenOptions", "CreateFileW", "CreateFileA",
    "CreateFile2", "WriteFile", "DeleteFile", "MoveFile", "CopyFile", "ReplaceFile", "CreateDirectory",
    "RemoveDirectory", "SetFileAttributes", "GENERIC_WRITE", "FILE_GENERIC_WRITE", "DeviceIoControl",
    // Display and system settings.
    "ChangeDisplaySettings", "SystemParametersInfo", "SetDisplayConfig", "SetFirmwareEnvironment",
    "ExitWindowsEx", "InitiateSystemShutdown", "InitiateShutdown",
    // Autostart and scheduled tasks.
    "CurrentVersion\\Run", "CurrentVersion\\\\Run", "schtasks", "ITaskService",
    // Starting other programs (only the Settings page is allowed, checked separately).
    "Command::new", "CreateProcess", "WinExec", "ShellExecuteEx",
];

/// `windows` crate features that would bring in file, device or shutdown APIs.
const FORBIDDEN_FEATURES: &[&str] = &[
    "Win32_Storage_FileSystem", "Win32_System_IO", "Win32_System_Shutdown", "Win32_Devices_DeviceAndDriverInstallation",
    "Win32_System_TaskScheduler", "Win32_Storage_Packaging", "Win32_System_Ioctl",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

fn source_lines() -> Vec<(String, usize, String)> {
    let mut files = Vec::new();
    rust_files(&root().join("src"), &mut files);
    assert!(!files.is_empty(), "no source found");
    let mut lines = Vec::new();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        for (i, l) in fs::read_to_string(&f).unwrap().lines().enumerate() {
            lines.push((name.clone(), i + 1, l.to_string()));
        }
    }
    lines
}

#[test]
fn source_contains_no_write_apis() {
    let hits: Vec<String> = source_lines()
        .into_iter()
        .filter_map(|(f, n, l)| {
            let lower = l.to_ascii_lowercase();
            FORBIDDEN
                .iter()
                .find(|p| lower.contains(&p.to_ascii_lowercase()))
                .map(|p| format!("{f}:{n}: [{p}] {}", l.trim()))
        })
        .collect();
    assert!(hits.is_empty(), "Write API found:\n{}", hits.join("\n"));
}

#[test]
fn only_program_started_is_the_settings_page() {
    let starts: Vec<String> = source_lines()
        .into_iter()
        .filter(|(_, _, l)| l.contains("ShellExecute"))
        .map(|(f, n, l)| format!("{f}:{n}: {}", l.trim()))
        .collect();
    assert!(!starts.is_empty(), "expected the Open power settings call");
    for s in &starts {
        assert!(s.contains("\"ms-settings:"), "launches something other than a Settings page: {s}");
    }
}

#[test]
fn registry_is_only_opened_for_reading() {
    for (f, n, l) in source_lines() {
        if l.contains("RegOpenKeyEx") && l.contains('(') {
            assert!(l.contains("KEY_READ"), "{f}:{n}: registry key opened without KEY_READ: {}", l.trim());
        }
    }
}

#[test]
fn wmi_is_only_queried() {
    for (f, n, l) in source_lines() {
        if l.contains(".query(\"") {
            assert!(l.contains("\"SELECT "), "{f}:{n}: WMI call that isn't a SELECT: {}", l.trim());
        }
    }
}

#[test]
fn cargo_features_bring_in_no_write_apis() {
    let toml = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    for f in FORBIDDEN_FEATURES {
        assert!(!toml.contains(&format!("\"{f}\"")), "Cargo.toml turns on {f}");
    }
}

#[test]
fn the_scan_would_catch_a_write() {
    // Guard against the scan silently matching nothing.
    let sample = "let _ = PowerWriteACValueIndex(None, &s, &g, &k, 0); std::fs::write(p, b);";
    let lower = sample.to_ascii_lowercase();
    assert!(FORBIDDEN.iter().any(|p| lower.contains(&p.to_ascii_lowercase())));
}
