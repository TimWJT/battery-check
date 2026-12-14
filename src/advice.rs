//! Turns a snapshot into plain-English alerts. No Windows calls here, so it is fully testable.

use windows::core::GUID;

use crate::model::{Alert, AlertLevel, PowerMode, PowerSnapshot};

pub const ENERGY_SAVER_FIX: &str = "Turn it off: press Win + A and click Energy saver.";
pub const POWER_MODE_FIX: &str = "Change it in Settings > System > Power & battery > Power mode.";
pub const ADVANCED_FIX: &str = "To change: Control Panel > Power Options > Change plan settings > Change advanced power settings (the \"Plugged in\" values).";

// Power mode "overlays" (the slider in Settings > Power & battery).
pub const OVERLAY_BEST_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
pub const OVERLAY_BETTER_BATTERY: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
pub const OVERLAY_BALANCED: GUID = GUID::from_u128(0);
pub const OVERLAY_BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

pub fn evaluate(s: &PowerSnapshot) -> Vec<Alert> {
    let mut alerts = Vec::new();

    if s.plugged_in == Some(true) {
        if s.energy_saver_on {
            alerts.push(
                Alert::new(AlertLevel::Warning, "Energy saver is still on, but you're plugged in", ENERGY_SAVER_FIX)
                    .reminding(),
            );
        }

        // Energy saver forces efficiency on its own, so only flag the mode when it's the setting itself.
        if s.mode_plugged_in == PowerMode::BestPowerEfficiency {
            alerts.push(
                Alert::new(
                    AlertLevel::Warning,
                    "Power mode for plugged in is set to \"Best power efficiency\"",
                    POWER_MODE_FIX,
                )
                .reminding(),
            );
        } else if s.mode_plugged_in == PowerMode::Balanced {
            alerts.push(Alert::new(
                AlertLevel::Warning,
                "Power mode for plugged in is \"Balanced\", not \"Best performance\"",
                POWER_MODE_FIX,
            ));
        }

        if matches!(s.energy_saver_auto_plugged_in, Some(v) if v >= 100) {
            alerts.push(Alert::new(
                AlertLevel::Warning,
                "\"Always use energy saver\" looks switched on",
                "Energy saver is set to stay on even when plugged in. Settings > System > Power & battery > Energy saver.",
            ));
        }

        if let Some(cap) = s.cpu_max_plugged_in.filter(|&c| c < 100) {
            alerts.push(Alert::new(
                AlertLevel::Warning,
                format!("The processor is capped at {cap}% when plugged in"),
                "Something lowered \"Maximum processor state\" for plugged in. Control Panel > Power Options > Change advanced power settings.",
            ));
        }

        let limits = performance_limits(s);
        if !limits.is_empty() {
            let mut detail = limits.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
            if limits.iter().any(|l| l.in_advanced_settings) {
                detail.push(' ');
                detail.push_str(ADVANCED_FIX);
            }
            let title = if limits.len() == 1 {
                "1 setting holds back performance when plugged in".to_string()
            } else {
                format!("{} settings hold back performance when plugged in", limits.len())
            };
            alerts.push(Alert::new(AlertLevel::Warning, title, detail));
        }

        if let Some(p) = s.battery_percent {
            if !s.charging && (50..100).contains(&p) && s.has_battery {
                alerts.push(Alert::new(
                    AlertLevel::Info,
                    format!("Plugged in but not charging (at {p}%)"),
                    "Usually a charge limit that protects the battery, such as Lenovo Vantage's battery charge threshold. That's normal.",
                ));
            }
        }
    } else if s.plugged_in == Some(false) {
        if s.energy_saver_on {
            alerts.push(Alert::new(
                AlertLevel::Info,
                "On battery with energy saver on",
                "That's what your settings ask for. It turns off again when you plug in, unless you switched it on yourself.",
            ));
        }

        if let Some(p) = s.battery_percent.filter(|&p| p <= 15) {
            alerts.push(Alert::new(AlertLevel::Warning, format!("Battery is low ({p}%)"), "Plug in soon."));
        }
    }

    if alerts.iter().all(|a| a.level != AlertLevel::Warning) {
        let good = match s.plugged_in {
            Some(true) => Alert::new(
                AlertLevel::Good,
                "Full performance",
                "You're plugged in and nothing is holding your PC back.",
            ),
            Some(false) => Alert::new(
                AlertLevel::Good,
                "Everything looks normal for running on battery",
                "Power saving on battery is what your settings ask for.",
            ),
            None => Alert::new(
                AlertLevel::Good,
                "Everything looks normal",
                "Nothing is holding your PC in a power-saving state.",
            ),
        };
        alerts.insert(0, good);
    }

    alerts
}

/// One thing holding back performance. `in_advanced_settings` = fixed in the power plan's advanced settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub text: String,
    pub in_advanced_settings: bool,
}

fn limit(text: impl Into<String>, adv: bool) -> Limit {
    Limit { text: text.into(), in_advanced_settings: adv }
}

/// Plugged-in settings that are below full performance, each as one plain sentence.
/// Settings this PC doesn't have are skipped.
pub fn performance_limits(s: &PowerSnapshot) -> Vec<Limit> {
    let mut limits = Vec::new();
    if let (Some(hz), Some(max)) = (s.refresh_hz, s.max_refresh_hz) {
        if max > hz {
            limits.push(limit(
                format!("The screen runs at {hz} Hz but can do {max} Hz (Settings > System > Display > Advanced display)."),
                false,
            ));
        }
    }
    match s.boost_plugged_in {
        Some(0) => limits.push(limit("Processor boost is off, so the processor never speeds up.", true)),
        Some(3 | 4 | 6) => limits.push(limit("Processor boost is set to an efficient mode, so it speeds up less.", true)),
        _ => {}
    }
    match s.intel_graphics_plugged_in {
        Some(0) => limits.push(limit("Intel graphics is on \"Maximum battery life\".", true)),
        Some(1) => limits.push(limit("Intel graphics is on \"Balanced\", not \"Maximum performance\".", true)),
        _ => {}
    }
    if matches!(s.pcie_plugged_in, Some(1 | 2)) {
        limits.push(limit("PCI Express power saving is on, which can add small delays.", true));
    }
    if matches!(s.wifi_plugged_in, Some(1..=3)) {
        limits.push(limit("Wi-Fi power saving is on, which can slow the connection.", true));
    }
    if matches!(s.video_plugged_in, Some(1 | 2)) {
        limits.push(limit("Video playback favours saving power over quality.", true));
    }
    limits
}

pub fn describe(mode: PowerMode) -> &'static str {
    match mode {
        PowerMode::BestPowerEfficiency => "Best power efficiency",
        PowerMode::Balanced => "Balanced",
        PowerMode::BestPerformance => "Best performance",
        PowerMode::NotUsed => "Not used by this plan",
        PowerMode::Unknown => "Unknown",
    }
}

pub fn mode_from_overlay(overlay: Option<GUID>) -> PowerMode {
    let Some(g) = overlay else { return PowerMode::Unknown };
    if g == OVERLAY_BALANCED {
        PowerMode::Balanced
    } else if g == OVERLAY_BEST_EFFICIENCY || g == OVERLAY_BETTER_BATTERY {
        PowerMode::BestPowerEfficiency
    } else if g == OVERLAY_BEST_PERFORMANCE {
        PowerMode::BestPerformance
    } else {
        PowerMode::Unknown
    }
}

// ---- formatting helpers ----

pub fn duration(seconds: u32) -> String {
    // 0 means never; some PCs store "never" as a huge number (about 68 years) instead.
    if seconds == 0 || seconds >= 365 * 24 * 3600 {
        return "Never".into();
    }
    if seconds < 60 {
        return format!("{seconds} sec");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes} min");
    }
    let (h, m) = (minutes / 60, minutes % 60);
    let hours = if h == 1 { "1 hr".to_string() } else { format!("{h} hrs") };
    if m == 0 {
        hours
    } else {
        format!("{hours} {m} min")
    }
}

pub fn energy_saver_trigger(percent: u32) -> String {
    match percent {
        0 => "Never by itself".into(),
        p if p >= 100 => "Always".into(),
        p => format!("Below {p}% battery"),
    }
}

pub fn time_left(secs: u32) -> String {
    if secs < 60 {
        return "under a minute".into();
    }
    let (h, m) = (secs / 3600, (secs / 60) % 60);
    if h == 0 {
        format!("{m} min")
    } else if m == 0 {
        format!("{h} hr")
    } else {
        format!("{h} hr {m} min")
    }
}

/// .NET "0.0": one decimal, halves rounded away from zero.
pub fn one_decimal(x: f64) -> String {
    format!("{:.1}", (x * 10.0).round() / 10.0)
}

/// .NET "0.#": at most one decimal, no trailing ".0".
pub fn up_to_one_decimal(x: f64) -> String {
    let r = (x * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugged_in(saver: bool) -> PowerSnapshot {
        PowerSnapshot {
            plugged_in: Some(true),
            battery_percent: Some(80),
            charging: true,
            energy_saver_on: saver,
            mode_plugged_in: PowerMode::BestPerformance,
            mode_on_battery: PowerMode::BestPowerEfficiency,
            mode_now: PowerMode::BestPerformance,
            cpu_max_plugged_in: Some(100),
            energy_saver_auto_plugged_in: Some(0),
            energy_saver_auto_on_battery: Some(100),
            ..Default::default()
        }
    }

    fn warnings(a: &[Alert]) -> Vec<&Alert> {
        a.iter().filter(|a| a.level == AlertLevel::Warning).collect()
    }

    #[test]
    fn plugged_in_with_saver_off_is_all_good() {
        let alerts = evaluate(&plugged_in(false));
        assert_eq!(alerts[0].level, AlertLevel::Good);
        assert!(warnings(&alerts).is_empty());
    }

    #[test]
    fn plugged_in_with_saver_on_warns_and_reminds() {
        let alerts = evaluate(&plugged_in(true));
        let w = warnings(&alerts);
        assert_eq!(w.len(), 1);
        assert!(w[0].remind);
        assert!(w[0].title.contains("Energy saver is still on"));
        assert!(!alerts.iter().any(|a| a.level == AlertLevel::Good));
    }

    #[test]
    fn saver_forcing_efficiency_does_not_double_warn() {
        let s = PowerSnapshot { mode_now: PowerMode::BestPowerEfficiency, ..plugged_in(true) };
        assert_eq!(warnings(&evaluate(&s)).len(), 1);
    }

    #[test]
    fn efficiency_mode_set_for_plugged_in_warns() {
        let s = PowerSnapshot { mode_plugged_in: PowerMode::BestPowerEfficiency, ..plugged_in(false) };
        assert!(warnings(&evaluate(&s)).iter().any(|a| a.title.starts_with("Power mode")));
    }

    #[test]
    fn on_battery_with_saver_on_is_only_info() {
        let s = PowerSnapshot { plugged_in: Some(false), charging: false, ..plugged_in(true) };
        let alerts = evaluate(&s);
        assert!(warnings(&alerts).is_empty());
        assert!(alerts.iter().any(|a| a.level == AlertLevel::Info));
    }

    #[test]
    fn always_use_energy_saver_and_cpu_cap_are_flagged() {
        let s = PowerSnapshot { energy_saver_auto_plugged_in: Some(100), cpu_max_plugged_in: Some(70), ..plugged_in(false) };
        let alerts = evaluate(&s);
        let titles: Vec<_> = warnings(&alerts).iter().map(|a| a.title.clone()).collect();
        assert!(titles.iter().any(|t| t.contains("Always use energy saver")));
        assert!(titles.iter().any(|t| t.contains("70%")));
    }

    #[test]
    fn all_good_plugged_in_says_full_performance() {
        let s = PowerSnapshot {
            boost_plugged_in: Some(2),
            intel_graphics_plugged_in: Some(2),
            pcie_plugged_in: Some(0),
            wifi_plugged_in: Some(0),
            video_plugged_in: Some(0),
            refresh_hz: Some(165),
            max_refresh_hz: Some(165),
            ..plugged_in(false)
        };
        assert_eq!(evaluate(&s)[0].title, "Full performance");
        assert!(performance_limits(&s).is_empty());
    }

    #[test]
    fn balanced_power_mode_plugged_in_warns_without_reminding() {
        let s = PowerSnapshot { mode_plugged_in: PowerMode::Balanced, ..plugged_in(false) };
        let alerts = evaluate(&s);
        let w = warnings(&alerts);
        assert_eq!(w.len(), 1);
        assert!(w[0].title.contains("Best performance"));
        assert!(!w[0].remind);
    }

    #[test]
    fn performance_limits_are_listed_in_one_warning() {
        let s = PowerSnapshot {
            boost_plugged_in: Some(0),
            intel_graphics_plugged_in: Some(1),
            pcie_plugged_in: Some(2),
            wifi_plugged_in: Some(3),
            video_plugged_in: Some(2),
            refresh_hz: Some(60),
            max_refresh_hz: Some(165),
            ..plugged_in(false)
        };
        assert_eq!(performance_limits(&s).len(), 6);
        let alerts = evaluate(&s);
        let w = warnings(&alerts);
        assert_eq!(w.len(), 1);
        assert!(w[0].title.starts_with("6 settings"));
        assert!(w[0].detail.contains("165 Hz"));
        assert!(w[0].detail.contains("Change advanced power settings"));
    }

    #[test]
    fn missing_settings_and_battery_side_are_not_limits() {
        assert!(performance_limits(&plugged_in(false)).is_empty());
        let on_battery = PowerSnapshot {
            plugged_in: Some(false),
            boost_plugged_in: Some(0),
            mode_plugged_in: PowerMode::Balanced,
            ..plugged_in(false)
        };
        assert!(warnings(&evaluate(&on_battery)).is_empty());
    }

    #[test]
    fn screen_only_limit_does_not_point_at_advanced_settings() {
        let s = PowerSnapshot { refresh_hz: Some(60), max_refresh_hz: Some(120), ..plugged_in(false) };
        let alerts = evaluate(&s);
        let w = warnings(&alerts);
        assert_eq!(w.len(), 1);
        assert!(w[0].title.starts_with("1 setting"));
        assert!(!w[0].detail.contains("advanced power settings"));
    }

    #[test]
    fn held_charge_is_explained_not_warned() {
        let s = PowerSnapshot { charging: false, battery_percent: Some(79), ..plugged_in(false) };
        assert!(evaluate(&s).iter().any(|a| a.level == AlertLevel::Info && a.title.contains("not charging")));
    }

    #[test]
    fn plan_without_the_power_mode_slider_is_not_flagged() {
        let s = PowerSnapshot {
            plugged_in: Some(true),
            battery_percent: Some(80),
            charging: true,
            cpu_max_plugged_in: Some(100),
            mode_plugged_in: PowerMode::NotUsed,
            mode_on_battery: PowerMode::NotUsed,
            mode_now: PowerMode::NotUsed,
            ..Default::default()
        };
        assert!(warnings(&evaluate(&s)).is_empty());
        assert_eq!(describe(PowerMode::NotUsed), "Not used by this plan");
    }

    #[test]
    fn duration_reads_like_settings() {
        for (secs, want) in [
            (0, "Never"),
            (30, "30 sec"),
            (300, "5 min"),
            (3600, "1 hr"),
            (5400, "1 hr 30 min"),
            (18000, "5 hrs"),
            (2147483520, "Never"),
            (u32::MAX, "Never"),
        ] {
            assert_eq!(duration(secs), want, "{secs}");
        }
    }

    #[test]
    fn energy_saver_trigger_text() {
        assert_eq!(energy_saver_trigger(0), "Never by itself");
        assert_eq!(energy_saver_trigger(20), "Below 20% battery");
        assert_eq!(energy_saver_trigger(100), "Always");
    }

    #[test]
    fn overlay_guids_map_to_modes() {
        assert_eq!(mode_from_overlay(Some(OVERLAY_BEST_EFFICIENCY)), PowerMode::BestPowerEfficiency);
        assert_eq!(mode_from_overlay(Some(OVERLAY_BETTER_BATTERY)), PowerMode::BestPowerEfficiency);
        assert_eq!(mode_from_overlay(Some(OVERLAY_BEST_PERFORMANCE)), PowerMode::BestPerformance);
        assert_eq!(mode_from_overlay(Some(GUID::zeroed())), PowerMode::Balanced);
        assert_eq!(mode_from_overlay(Some(GUID::from_u128(0x1234))), PowerMode::Unknown);
        assert_eq!(mode_from_overlay(None), PowerMode::Unknown);
    }

    #[test]
    fn time_left_and_numbers_format_like_before() {
        assert_eq!(time_left(30), "under a minute");
        assert_eq!(time_left(45 * 60), "45 min");
        assert_eq!(time_left(2 * 3600), "2 hr");
        assert_eq!(time_left(2 * 3600 + 5 * 60), "2 hr 5 min");
        assert_eq!(one_decimal(12.25), "12.3");
        assert_eq!(one_decimal(-3.0), "-3.0");
        assert_eq!(up_to_one_decimal(57.0), "57");
        assert_eq!(up_to_one_decimal(57.04), "57");
        assert_eq!(up_to_one_decimal(57.36), "57.4");
    }
}
