//! What one read of the PC found. No Windows calls here.

/// The Windows 11 "Power mode" picked in Settings > System > Power & battery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PowerMode {
    #[default]
    Unknown,
    BestPowerEfficiency,
    Balanced,
    BestPerformance,
    /// The active power plan isn't Balanced, so Windows doesn't use the slider.
    NotUsed,
}

/// One power setting, with its plugged-in and on-battery values already turned into words.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingRow {
    pub group: &'static str,
    pub name: &'static str,
    pub plugged_in: String,
    pub on_battery: String,
    pub hint: Option<&'static str>,
}

impl SettingRow {
    pub fn changes_when_unplugged(&self) -> bool {
        self.plugged_in != self.on_battery
    }
}

/// Everything the app read in one pass. `None` means "Windows didn't say".
#[derive(Debug, Clone, PartialEq)]
pub struct PowerSnapshot {
    /// Local time of the read: hour (0-23), minute, second.
    pub read_at: (u16, u16, u16),

    pub plugged_in: Option<bool>,
    pub has_battery: bool,
    pub battery_percent: Option<i32>,
    pub charging: bool,
    /// Seconds of battery left (only on battery).
    pub time_left_secs: Option<u32>,
    /// Positive = charging, negative = draining, in watts.
    pub battery_watts: Option<f64>,
    pub full_charge_wh: Option<f64>,

    pub energy_saver_on: bool,
    /// Battery % at which energy saver turns itself on (on battery). 100 = always, 0 = never.
    pub energy_saver_auto_on_battery: Option<i32>,
    /// Same, but for when plugged in. 100 here means "Always use energy saver".
    pub energy_saver_auto_plugged_in: Option<i32>,

    pub power_plan_name: String,
    pub mode_plugged_in: PowerMode,
    pub mode_on_battery: PowerMode,
    pub mode_now: PowerMode,

    pub cpu_max_plugged_in: Option<i32>,

    // Raw plugged-in values of settings that can hold back performance (None = not on this PC).
    /// Processor boost: 0 off, 1 on, 2 aggressive, 3/4/6 efficient modes, 5 aggressive at guaranteed.
    pub boost_plugged_in: Option<u32>,
    /// Intel graphics power plan: 0 maximum battery life, 1 balanced, 2 maximum performance.
    pub intel_graphics_plugged_in: Option<u32>,
    /// PCI Express link state power management: 0 off, 1 moderate, 2 maximum.
    pub pcie_plugged_in: Option<u32>,
    /// Wi-Fi power saving: 0 off, 1 low, 2 medium, 3 maximum.
    pub wifi_plugged_in: Option<u32>,
    /// When playing video: 0 best quality, 1 balanced, 2 save power.
    pub video_plugged_in: Option<u32>,

    pub brightness_percent: Option<i32>,
    pub refresh_hz: Option<i32>,
    pub max_refresh_hz: Option<i32>,

    pub settings: Vec<SettingRow>,
    pub read_errors: Vec<String>,
}

impl Default for PowerSnapshot {
    fn default() -> Self {
        Self {
            read_at: (0, 0, 0),
            plugged_in: None,
            has_battery: true,
            battery_percent: None,
            charging: false,
            time_left_secs: None,
            battery_watts: None,
            full_charge_wh: None,
            energy_saver_on: false,
            energy_saver_auto_on_battery: None,
            energy_saver_auto_plugged_in: None,
            power_plan_name: String::new(),
            mode_plugged_in: PowerMode::Unknown,
            mode_on_battery: PowerMode::Unknown,
            mode_now: PowerMode::Unknown,
            cpu_max_plugged_in: None,
            boost_plugged_in: None,
            intel_graphics_plugged_in: None,
            pcie_plugged_in: None,
            wifi_plugged_in: None,
            video_plugged_in: None,
            brightness_percent: None,
            refresh_hz: None,
            max_refresh_hz: None,
            settings: Vec::new(),
            read_errors: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertLevel {
    Good,
    Info,
    Warning,
}

/// A message for the top of the window. `remind` = also worth a pop-up notification.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub level: AlertLevel,
    pub title: String,
    pub detail: String,
    pub remind: bool,
}

impl Alert {
    pub fn new(level: AlertLevel, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { level, title: title.into(), detail: detail.into(), remind: false }
    }

    pub fn reminding(mut self) -> Self {
        self.remind = true;
        self
    }
}
