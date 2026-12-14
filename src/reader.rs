//! Reads power and battery state from Windows. READ-ONLY by design: it only calls
//! Get/Read/Enum APIs, opens registry keys with KEY_READ, and runs WMI SELECT queries.
//! tests/read_only.rs scans this folder and fails the build if a write API ever appears.

use std::sync::Mutex;

use windows::core::{w, BSTR, GUID, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HLOCAL, LocalFree, ERROR_SUCCESS};
use windows::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoSetProxyBlanket, CLSCTX_INPROC_SERVER, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerReadFriendlyName,
    SYSTEM_POWER_STATUS,
};
use windows::Win32::System::Registry::{RegCloseKey, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BOOL, VT_BSTR, VT_I2, VT_I4, VT_UI1, VT_UI2, VT_UI4};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

use crate::advice;
use crate::model::{PowerMode, PowerSnapshot, SettingRow};

const fn g(v: u128) -> GUID {
    GUID::from_u128(v)
}

const SUB_VIDEO: GUID = g(0x7516b95f_f776_4464_8c53_06167f40cc99);
const SUB_SLEEP: GUID = g(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const SUB_PROCESSOR: GUID = g(0x54533251_82be_4824_96c1_47b60b740d00);
const SUB_BUTTONS: GUID = g(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const SUB_DISK: GUID = g(0x0012ee47_9041_4b5d_9b77_535fba8b1442);
const SUB_PCI: GUID = g(0x501a4d13_42af_4429_9fd1_a8218c268e20);
const SUB_USB: GUID = g(0x2a737441_1930_4402_8d77_b2bebba308a3);
const SUB_WIRELESS: GUID = g(0x19cbb8fa_5279_450e_9fac_8a3d5fedd0c1);
const SUB_MULTIMEDIA: GUID = g(0x9596fb26_9850_41fd_ac3e_f7c3c00afd4b);
const SUB_ENERGY_SAVER: GUID = g(0xde830923_a562_41af_a086_e3a2c6bad2da);
const SUB_INTEL_GRAPHICS: GUID = g(0x44f3beca_a7c0_460e_9df2_bb8b99e0cba6);

const ES_CHARGE_LEVEL: GUID = g(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);
const CPU_MAX: GUID = g(0xbc5038f7_23e0_4960_96da_33abaf5935ec);
const BOOST: GUID = g(0xbe337238_0d82_4146_a960_4f3749d470c7);
const INTEL_GRAPHICS_PLAN: GUID = g(0x3619c3f2_afb2_4afc_b0e9_e7fef372de36);
const PCIE_ASPM: GUID = g(0xee12f906_d277_404b_b6da_e5fa1a576df5);
const WIFI_SAVING: GUID = g(0x12bbebe6_58d6_4636_95bb_3217ef867c1a);
const WHEN_PLAYING_VIDEO: GUID = g(0x34c7b99f_9a6d_4b3c_8dc7_b6693b78cef4);

const BALANCED_PLAN: GUID = g(0x381b4222_f694_41f0_9685_ff5bb260df2e);

/// Highest believable battery charge/discharge rate, in mW. Anything above is a driver's
/// "unknown" sentinel (0xFFFFFFFF, 0x80000000) rather than a real reading.
pub const MAX_PLAUSIBLE_RATE_MW: i64 = 500_000;

const LID_ACTIONS: &[&str] = &["Do nothing", "Sleep", "Hibernate", "Shut down"];
const BUTTON_ACTIONS: &[&str] = &["Do nothing", "Sleep", "Hibernate", "Shut down", "Turn off the display"];
const BOOST_MODES: &[&str] = &[
    "Off",
    "On",
    "Aggressive",
    "Efficient",
    "Efficient aggressive",
    "Aggressive at guaranteed",
    "Efficient aggressive at guaranteed",
];

fn pick(names: &[&str], v: u32) -> String {
    names.get(v as usize).map(|s| s.to_string()).unwrap_or_else(|| format!("Option {v}"))
}

fn pct(v: u32) -> String {
    format!("{v}%")
}

fn on_off(v: u32) -> String {
    if v == 0 { "Off" } else { "On" }.into()
}

struct SettingDef {
    group: &'static str,
    name: &'static str,
    sub: GUID,
    setting: GUID,
    format: fn(u32) -> String,
    hint: Option<&'static str>,
}

const fn def(group: &'static str, name: &'static str, sub: GUID, setting: GUID, format: fn(u32) -> String, hint: Option<&'static str>) -> SettingDef {
    SettingDef { group, name, sub, setting, format, hint }
}

static DEFS: &[SettingDef] = &[
    def("Energy saver", "Turns on by itself", SUB_ENERGY_SAVER, ES_CHARGE_LEVEL, advice::energy_saver_trigger,
        Some("\"Always\" on battery means energy saver comes on every time you unplug.")),
    def("Energy saver", "How strict it is", SUB_ENERGY_SAVER, g(0x5c5bb349_ad29_4ee2_9d0b_2b25270f7a81),
        |v| if v == 1 { "Aggressive" } else { "Standard" }.into(),
        Some("Aggressive limits more background work and visual effects.")),
    def("Energy saver", "Screen brightness while it's on", SUB_ENERGY_SAVER, g(0x13d09884_f74e_474a_a852_b6bde8ad03a8),
        |v| format!("{v}% of normal"), None),

    def("Screen and sleep", "Turn off the screen after", SUB_VIDEO, g(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e), advice::duration, None),
    def("Screen and sleep", "Dim the screen after", SUB_VIDEO, g(0x17aaa29b_8b43_4b94_aafe_35f64daaf1ee), advice::duration, None),
    def("Screen and sleep", "Adaptive brightness", SUB_VIDEO, g(0xfbd9aa66_9553_4097_ba44_ed6e9d65eab8), on_off, None),
    def("Screen and sleep", "Sleep after", SUB_SLEEP, g(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da), advice::duration, None),
    def("Screen and sleep", "Hibernate after", SUB_SLEEP, g(0x9d7815a6_7ee4_497e_8888_515a05f02364), advice::duration, None),
    def("Screen and sleep", "Closing the lid", SUB_BUTTONS, g(0x5ca83367_6e45_459f_a27b_476b1d01c936), |v| pick(LID_ACTIONS, v), None),
    def("Screen and sleep", "Pressing the power button", SUB_BUTTONS, g(0x7648efa3_dd9c_4e3e_b566_50f929386280), |v| pick(BUTTON_ACTIONS, v), None),

    def("Speed", "Maximum processor speed", SUB_PROCESSOR, CPU_MAX, pct,
        Some("Below 100% caps how fast the processor can run.")),
    def("Speed", "Minimum processor speed", SUB_PROCESSOR, g(0x893dee8e_2bef_41e0_89c6_b55d0929964c), pct, None),
    def("Speed", "Processor boost", SUB_PROCESSOR, BOOST, |v| pick(BOOST_MODES, v),
        Some("Boost is the short burst of extra speed. Off makes the PC feel slower but cooler.")),
    def("Speed", "Intel graphics", SUB_INTEL_GRAPHICS, INTEL_GRAPHICS_PLAN,
        |v| pick(&["Maximum battery life", "Balanced", "Maximum performance"], v),
        Some("The built-in Intel graphics' own power plan.")),
    def("Speed", "When playing video", SUB_MULTIMEDIA, WHEN_PLAYING_VIDEO,
        |v| pick(&["Best quality", "Balanced", "Saves power"], v), None),
    def("Speed", "Video quality bias", SUB_MULTIMEDIA, g(0x10778347_1370_4ee0_8bbd_33bdacaade49),
        |v| if v == 0 { "Saves power" } else { "Best quality" }.into(), None),

    def("Devices", "Wi-Fi power saving", SUB_WIRELESS, WIFI_SAVING,
        |v| pick(&["Off (fastest)", "Low", "Medium", "Maximum"], v), None),
    def("Devices", "USB power saving", SUB_USB, g(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226), on_off, None),
    def("Devices", "PCI Express power saving", SUB_PCI, PCIE_ASPM, |v| pick(&["Off", "Moderate", "Maximum"], v), None),
    def("Devices", "Turn off hard disk after", SUB_DISK, g(0x6738e2c4_e8a5_4a42_b16a_e040e769756e), advice::duration, None),
];

/// One read of everything. `full = false` skips the screen and capacity reads, which only the
/// visible window shows; the tray icon and reminders don't need them.
/// Call on a thread where COM is initialised (WMI).
pub fn read(full: bool) -> PowerSnapshot {
    let mut errors = Vec::new();
    let mut s = PowerSnapshot::default();

    // 1. Plugged in, battery %, energy saver on/off.
    let mut ps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut ps) }.is_ok() {
        let plugged_in = match ps.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let (has_battery, charging) = battery_flags(ps.BatteryFlag);
        s.plugged_in = plugged_in;
        s.has_battery = has_battery;
        s.battery_percent = (ps.BatteryLifePercent <= 100).then_some(ps.BatteryLifePercent as i32);
        s.charging = charging;
        let life = ps.BatteryLifeTime as i32;
        s.time_left_secs = (life > 0 && plugged_in == Some(false)).then_some(life as u32);
        s.energy_saver_on = ps.SystemStatusFlag == 1;
    } else {
        errors.push("Couldn't read battery status.".to_string());
    }

    // 2. Battery rate and capacity (WMI, may be missing on some PCs).
    let wmi = Wmi::connect();
    if let Some(wmi) = &wmi {
        // Desktops and some laptops don't expose these. Not worth an error line.
        let _ = (|| -> Option<()> {
            let rows = wmi.query("SELECT ChargeRate, DischargeRate, Charging, Discharging FROM BatteryStatus")?;
            let mut rates = Vec::new();
            let mut any_charging = false;
            for o in &rows {
                let charge = wmi_int(o, w!("ChargeRate")).unwrap_or(0);
                let discharge = wmi_int(o, w!("DischargeRate")).unwrap_or(0);
                any_charging |= wmi_int(o, w!("Charging")).unwrap_or(0) != 0;
                rates.push((charge, discharge));
            }
            if !rates.is_empty() {
                s.battery_watts = combined_watts(&rates);
                s.charging = s.charging || any_charging;
            }
            if full {
                let mut total_mwh: i64 = 0;
                for o in &wmi.query("SELECT FullChargedCapacity FROM BatteryFullChargedCapacity")? {
                    let mwh = wmi_int(o, w!("FullChargedCapacity")).unwrap_or(0);
                    if mwh > 0 && mwh < 10_000_000 {
                        total_mwh += mwh;
                    }
                }
                if total_mwh > 0 {
                    s.full_charge_wh = Some(total_mwh as f64 / 1000.0);
                }
            }
            Some(())
        })();
    }

    // 3. Power plan settings, plugged in vs on battery.
    let mut active: Option<GUID> = None;
    unsafe {
        let mut ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut ptr) == ERROR_SUCCESS && !ptr.is_null() {
            let scheme = *ptr;
            let _ = LocalFree(Some(HLOCAL(ptr as _)));
            active = Some(scheme);
            for d in DEFS {
                let ac = read_index(&scheme, &d.sub, &d.setting, true);
                let dc = read_index(&scheme, &d.sub, &d.setting, false);
                if ac.is_none() && dc.is_none() {
                    continue; // setting not present on this PC
                }
                let f = |v: Option<u32>| v.map(d.format).unwrap_or_else(|| "\u{2014}".to_string());
                s.settings.push(SettingRow {
                    group: d.group,
                    name: d.name,
                    plugged_in: f(ac),
                    on_battery: f(dc),
                    hint: d.hint,
                });
            }
            s.power_plan_name = read_scheme_name(&scheme).unwrap_or_else(|| "Unknown plan".into());
            s.energy_saver_auto_on_battery = percent(read_index(&scheme, &SUB_ENERGY_SAVER, &ES_CHARGE_LEVEL, false));
            s.energy_saver_auto_plugged_in = percent(read_index(&scheme, &SUB_ENERGY_SAVER, &ES_CHARGE_LEVEL, true));
            s.cpu_max_plugged_in = percent(read_index(&scheme, &SUB_PROCESSOR, &CPU_MAX, true));
            s.boost_plugged_in = read_index(&scheme, &SUB_PROCESSOR, &BOOST, true);
            s.intel_graphics_plugged_in = read_index(&scheme, &SUB_INTEL_GRAPHICS, &INTEL_GRAPHICS_PLAN, true);
            s.pcie_plugged_in = read_index(&scheme, &SUB_PCI, &PCIE_ASPM, true);
            s.wifi_plugged_in = read_index(&scheme, &SUB_WIRELESS, &WIFI_SAVING, true);
            s.video_plugged_in = read_index(&scheme, &SUB_MULTIMEDIA, &WHEN_PLAYING_VIDEO, true);
        } else {
            errors.push("Couldn't read the active power plan.".to_string());
        }
    }

    // 4. Power mode slider: one value for plugged in, one for battery, and the one in use now.
    let (ac_overlay, dc_overlay) = read_overlays();
    let effective = effective_overlay();
    // Windows 11 only applies the power mode slider on the Balanced plan. Under any other plan the
    // stored slider values are leftovers, so don't report (or warn about) them.
    if matches!(active, Some(plan) if plan != BALANCED_PLAN) {
        s.mode_plugged_in = PowerMode::NotUsed;
        s.mode_on_battery = PowerMode::NotUsed;
        s.mode_now = PowerMode::NotUsed;
    } else {
        s.mode_plugged_in = advice::mode_from_overlay(ac_overlay);
        s.mode_on_battery = advice::mode_from_overlay(dc_overlay);
        s.mode_now = advice::mode_from_overlay(
            effective.or(if s.plugged_in == Some(false) { dc_overlay } else { ac_overlay }),
        );
    }

    // 5. Screen: brightness and refresh rate (window only).
    if full {
        if let Some(wmi) = &wmi {
            // External monitors have no WMI brightness.
            if let Some(rows) = wmi.query("SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active = TRUE") {
                let best = rows.iter().map(|o| wmi_int(o, w!("CurrentBrightness")).unwrap_or(0) as i32).max();
                if best.is_some() {
                    s.brightness_percent = best;
                }
            }
        }
        let (now, max) = read_refresh();
        s.refresh_hz = now;
        s.max_refresh_hz = max;
    }

    s.read_errors = errors;
    s.read_at = local_time();
    s
}

pub fn local_time() -> (u16, u16, u16) {
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute, t.wSecond)
}

fn read_index(scheme: &GUID, sub: &GUID, setting: &GUID, ac: bool) -> Option<u32> {
    let mut v = 0u32;
    let r = unsafe {
        if ac {
            PowerReadACValueIndex(None, Some(scheme), Some(sub), Some(setting), &mut v).0
        } else {
            PowerReadDCValueIndex(None, Some(scheme), Some(sub), Some(setting), &mut v)
        }
    };
    (r == 0).then_some(v)
}

fn read_scheme_name(scheme: &GUID) -> Option<String> {
    unsafe {
        let mut size = 0u32;
        if PowerReadFriendlyName(None, Some(scheme), None, None, None, &mut size) != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if PowerReadFriendlyName(None, Some(scheme), None, None, Some(buf.as_mut_ptr() as *mut u8), &mut size) != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

/// The plugged-in and on-battery power mode overlays. `None` when the key isn't there;
/// a missing or unreadable value inside the key means Balanced (the all-zero GUID).
fn read_overlays() -> (Option<GUID>, Option<GUID>) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!(r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes"), None, KEY_READ, &mut key)
            != ERROR_SUCCESS
        {
            return (None, None);
        }
        let ac = reg_string(key, w!("ActiveOverlayAcPowerScheme")).and_then(|s| parse_guid(&s)).unwrap_or(GUID::zeroed());
        let dc = reg_string(key, w!("ActiveOverlayDcPowerScheme")).and_then(|s| parse_guid(&s)).unwrap_or(GUID::zeroed());
        let _ = RegCloseKey(key);
        (Some(ac), Some(dc))
    }
}

unsafe fn reg_string(key: HKEY, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let r = unsafe {
        RegGetValueW(key, PCWSTR::null(), name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// PowerGetEffectiveOverlayScheme is missing on older Windows, so it's looked up at run time.
fn effective_overlay() -> Option<GUID> {
    unsafe {
        let module = LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let f = GetProcAddress(module, PCSTR(c"PowerGetEffectiveOverlayScheme".as_ptr() as *const u8))?;
        let f: unsafe extern "system" fn(*mut GUID) -> u32 = std::mem::transmute(f);
        let mut out = GUID::zeroed();
        (f(&mut out) == 0).then_some(out)
    }
}

// The list of display modes only changes with the screen, so the fastest rate for a resolution
// is worked out once instead of walking every mode on each 5-second read.
static MAX_REFRESH_CACHE: Mutex<Option<(u32, u32, u32)>> = Mutex::new(None);

fn read_refresh() -> (Option<i32>, Option<i32>) {
    unsafe {
        let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return (None, None);
        }
        let (now, w, h) = (mode.dmDisplayFrequency, mode.dmPelsWidth, mode.dmPelsHeight);
        let mut cache = MAX_REFRESH_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let mut max = match *cache {
            Some((cw, ch, cmax)) if cw == w && ch == h => cmax,
            _ => {
                let mut max = 0;
                let mut probe = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
                let mut i = 0u32;
                while i <= 2000 && EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut probe).as_bool() {
                    if probe.dmPelsWidth == w && probe.dmPelsHeight == h {
                        max = max.max(probe.dmDisplayFrequency);
                    }
                    i += 1;
                }
                *cache = Some((w, h, max));
                max
            }
        };
        max = max.max(now);
        let now = now as i32;
        let max = max as i32;
        ((now > 1).then_some(now), (max > 1).then_some(max))
    }
}

/// Reads GetSystemPowerStatus' BatteryFlag. 255 means Windows doesn't know, so it's treated as
/// "has a battery, not known to be charging" rather than "no battery".
pub fn battery_flags(flag: u8) -> (bool, bool) {
    if flag == 255 {
        (true, false)
    } else {
        (flag & 128 == 0, flag & 8 != 0)
    }
}

/// Combines every battery's rate into watts: positive = charging, negative = draining.
/// Rates the driver marks unknown are skipped; `None` when no battery gave a usable rate.
pub fn combined_watts(batteries: &[(i64, i64)]) -> Option<f64> {
    let ok = |v: i64| (0..=MAX_PLAUSIBLE_RATE_MW).contains(&v);
    let mut net = 0i64;
    let mut any = false;
    for &(charge, discharge) in batteries {
        let (c_ok, d_ok) = (ok(charge), ok(discharge));
        if !c_ok && !d_ok {
            continue;
        }
        any = true;
        if c_ok && charge > 0 {
            net += charge;
        } else if d_ok && discharge > 0 {
            net -= discharge;
        }
    }
    any.then(|| net as f64 / 1000.0)
}

/// A power setting percentage, or `None` when the stored value isn't one (e.g. 0xFFFFFFFF).
pub fn percent(v: Option<u32>) -> Option<i32> {
    v.filter(|&x| x <= 100).map(|x| x as i32)
}

/// Parses a GUID string the way .NET's Guid.TryParse does for the registry's formats:
/// with or without braces, with or without hyphens.
pub fn parse_guid(s: &str) -> Option<GUID> {
    let s = s.trim();
    let s = s.strip_prefix('{').and_then(|x| x.strip_suffix('}')).unwrap_or(s);
    let s = s.strip_prefix('(').and_then(|x| x.strip_suffix(')')).unwrap_or(s);
    let hex: String = if s.len() == 36 {
        let b = s.as_bytes();
        if [8, 13, 18, 23].iter().any(|&i| b[i] != b'-') {
            return None;
        }
        s.chars().filter(|&c| c != '-').collect()
    } else {
        s.to_string()
    };
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok().map(GUID::from_u128)
}

// ---------------------------------------------------------------------------------------------
// WMI (root\wmi), SELECT queries only
// ---------------------------------------------------------------------------------------------

struct Wmi {
    services: IWbemServices,
}

impl Wmi {
    fn connect() -> Option<Self> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
            let services = locator
                .ConnectServer(&BSTR::from(r"root\wmi"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None::<&IWbemContext>)
                .ok()?;
            // RPC_C_AUTHN_WINNT = 10, RPC_C_AUTHZ_NONE = 0.
            CoSetProxyBlanket(&services, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)
                .ok()?;
            Some(Self { services })
        }
    }

    fn query(&self, wql: &str) -> Option<Vec<IWbemClassObject>> {
        unsafe {
            let e: IEnumWbemClassObject = self
                .services
                .ExecQuery(
                    &BSTR::from("WQL"),
                    &BSTR::from(wql),
                    WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                    None::<&IWbemContext>,
                )
                .ok()?;
            let mut out = Vec::new();
            loop {
                let mut row = [None];
                let mut got = 0u32;
                let hr = e.Next(WBEM_INFINITE, &mut row, &mut got);
                if hr.is_err() {
                    // e.g. the class doesn't exist on this PC.
                    return if out.is_empty() { None } else { Some(out) };
                }
                match row[0].take() {
                    Some(o) if got == 1 => out.push(o),
                    _ => break,
                }
            }
            Some(out)
        }
    }
}

/// An integer or boolean property. WMI hands uint32 over as a signed VT_I4, so the CIM type
/// is used to read it back unsigned (0xFFFFFFFF stays 4294967295, as .NET reads it).
fn wmi_int(o: &IWbemClassObject, name: PCWSTR) -> Option<i64> {
    unsafe {
        let mut v = VARIANT::default();
        let mut cim = 0i32;
        o.Get(name, 0, &mut v, Some(&mut cim), None).ok()?;
        let inner = &v.Anonymous.Anonymous;
        let u = &inner.Anonymous;
        let out = match inner.vt {
            VT_I4 if cim == 19 => Some(u.lVal as u32 as i64), // CIM_UINT32
            VT_I4 => Some(u.lVal as i64),
            VT_UI4 => Some(u.ulVal as i64),
            VT_I2 => Some(u.iVal as i64),
            VT_UI2 => Some(u.uiVal as i64),
            VT_UI1 => Some(u.bVal as i64),
            VT_BOOL => Some((u.boolVal.0 != 0) as i64),
            VT_BSTR => u.bstrVal.to_string().trim().parse().ok(), // 64-bit integers come as strings
            _ => None,
        };
        let _ = VariantClear(&mut v);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_rate_sentinels_are_ignored() {
        assert_eq!(combined_watts(&[(0xFFFF_FFFF, 0xFFFF_FFFF)]), None);
        assert_eq!(combined_watts(&[(0xFFFF_FFFF, 12_500)]), Some(-12.5));
        assert_eq!(combined_watts(&[]), None);
    }

    #[test]
    fn battery_flag_unknown_is_not_no_battery() {
        assert_eq!(battery_flags(255), (true, false));
        assert_eq!(battery_flags(128), (false, false));
        assert_eq!(battery_flags(8 | 1), (true, true));
        assert_eq!(battery_flags(1), (true, false));
    }

    #[test]
    fn two_batteries_add_up() {
        assert_eq!(combined_watts(&[(0, 12_000), (0, 8_000)]), Some(-20.0));
        assert_eq!(combined_watts(&[(25_000, 0), (5_000, 0)]), Some(30.0));
        assert_eq!(combined_watts(&[(0, 0)]), Some(0.0));
    }

    #[test]
    fn out_of_range_percentages_read_as_unknown() {
        assert_eq!(percent(Some(u32::MAX)), None);
        assert_eq!(percent(None), None);
        assert_eq!(percent(Some(100)), Some(100));
        assert_eq!(percent(Some(0)), Some(0));
    }

    #[test]
    fn guids_parse_like_dotnet() {
        let want = advice::OVERLAY_BEST_PERFORMANCE;
        assert_eq!(parse_guid("ded574b5-45a0-4f42-8737-46345c09c238"), Some(want));
        assert_eq!(parse_guid("{DED574B5-45A0-4F42-8737-46345C09C238}"), Some(want));
        assert_eq!(parse_guid("ded574b545a04f42873746345c09c238"), Some(want));
        assert_eq!(parse_guid("00000000-0000-0000-0000-000000000000"), Some(GUID::zeroed()));
        assert_eq!(parse_guid(""), None);
        assert_eq!(parse_guid("not a guid"), None);
        assert_eq!(parse_guid("ded574b5x45a0-4f42-8737-46345c09c238"), None);
    }

    #[test]
    fn setting_formats_match_the_old_app() {
        assert_eq!(pick(LID_ACTIONS, 1), "Sleep");
        assert_eq!(pick(LID_ACTIONS, 9), "Option 9");
        assert_eq!(pick(BOOST_MODES, 2), "Aggressive");
        assert_eq!(DEFS.len(), 20);
    }

    /// Prints one read in the same shape as the old .NET reader, for side-by-side checks:
    /// `cargo test --release dump_this_pc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn dump_this_pc() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let s = read(true);
        let o = |v: Option<i32>| v.map(|x| x.to_string()).unwrap_or_default();
        let u = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_default();
        let f = |v: Option<f64>| v.map(|x| x.to_string()).unwrap_or_default();
        println!("plugged_in={:?} has_battery={} pct={} charging={} time_left={}", s.plugged_in, s.has_battery, o(s.battery_percent), s.charging, u(s.time_left_secs));
        println!("watts={} full_wh={} saver={} auto_dc={} auto_ac={}", f(s.battery_watts), f(s.full_charge_wh), s.energy_saver_on, o(s.energy_saver_auto_on_battery), o(s.energy_saver_auto_plugged_in));
        println!("plan={} mode_ac={:?} mode_dc={:?} mode_now={:?} cpu_max={}", s.power_plan_name, s.mode_plugged_in, s.mode_on_battery, s.mode_now, o(s.cpu_max_plugged_in));
        println!("boost={} intel={} pcie={} wifi={} video={}", u(s.boost_plugged_in), u(s.intel_graphics_plugged_in), u(s.pcie_plugged_in), u(s.wifi_plugged_in), u(s.video_plugged_in));
        println!("brightness={} hz={} max_hz={} errors={}", o(s.brightness_percent), o(s.refresh_hz), o(s.max_refresh_hz), s.read_errors.join("|"));
        for r in &s.settings {
            println!("row {} / {} = {} | {}", r.group, r.name, r.plugged_in, r.on_battery);
        }
        for a in advice::evaluate(&s) {
            println!("alert {:?} {} :: {}", a.level, a.title, a.detail);
        }
    }

    /// Real read on the machine running the tests. Read twice: the plan settings must not
    /// differ, which also shows the first read didn't alter anything.
    #[test]
    fn reading_this_pc_works_and_changes_nothing() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let a = read(true);
        let b = read(true);
        let rows = |s: &PowerSnapshot| s.settings.iter().map(|r| format!("{}|{}", r.plugged_in, r.on_battery)).collect::<Vec<_>>();
        assert_eq!(rows(&a), rows(&b));
        assert_eq!(a.mode_plugged_in, b.mode_plugged_in);
        assert_eq!(a.mode_on_battery, b.mode_on_battery);
    }
}
