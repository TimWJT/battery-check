using System;
using System.Collections.Generic;
using System.Linq;

namespace BatteryCheck.Core;

/// <summary>Turns a snapshot into plain-English alerts. No Windows calls here, so it is fully testable.</summary>
public static class Advice
{
    public const string EnergySaverFix = "Turn it off: press Win + A and click Energy saver.";
    public const string PowerModeFix = "Change it in Settings > System > Power & battery > Power mode.";
    public const string AdvancedFix = "To change: Control Panel > Power Options > Change plan settings > Change advanced power settings (the \"Plugged in\" values).";

    public static IReadOnlyList<Alert> Evaluate(PowerSnapshot s)
    {
        var alerts = new List<Alert>();

        if (s.PluggedIn == true)
        {
            if (s.EnergySaverOn)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    "Energy saver is still on, but you're plugged in",
                    EnergySaverFix, Remind: true));
            }

            // Energy saver forces efficiency on its own, so only flag the mode when it's the setting itself.
            if (s.ModePluggedIn == PowerMode.BestPowerEfficiency)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    "Power mode for plugged in is set to \"Best power efficiency\"",
                    PowerModeFix, Remind: true));
            }
            else if (s.ModePluggedIn == PowerMode.Balanced)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    "Power mode for plugged in is \"Balanced\", not \"Best performance\"",
                    PowerModeFix));
            }

            if (s.EnergySaverAutoPluggedIn is >= 100)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    "\"Always use energy saver\" looks switched on",
                    "Energy saver is set to stay on even when plugged in. Settings > System > Power & battery > Energy saver."));
            }

            if (s.CpuMaxPluggedIn is < 100)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    $"The processor is capped at {s.CpuMaxPluggedIn}% when plugged in",
                    "Something lowered \"Maximum processor state\" for plugged in. Control Panel > Power Options > Change advanced power settings."));
            }

            var limits = PerformanceLimits(s);
            if (limits.Count > 0)
            {
                string detail = string.Join(" ", limits.Select(l => l.Text));
                if (limits.Any(l => l.InAdvancedSettings)) detail += " " + AdvancedFix;
                alerts.Add(new Alert(AlertLevel.Warning,
                    limits.Count == 1 ? "1 setting holds back performance when plugged in" : $"{limits.Count} settings hold back performance when plugged in",
                    detail));
            }

            if (!s.Charging && s.BatteryPercent is >= 50 and < 100 && s.HasBattery)
            {
                alerts.Add(new Alert(AlertLevel.Info,
                    $"Plugged in but not charging (at {s.BatteryPercent}%)",
                    "Usually a charge limit that protects the battery, such as Lenovo Vantage's battery charge threshold. That's normal."));
            }
        }
        else if (s.PluggedIn == false)
        {
            if (s.EnergySaverOn)
            {
                alerts.Add(new Alert(AlertLevel.Info,
                    "On battery with energy saver on",
                    "That's what your settings ask for. It turns off again when you plug in, unless you switched it on yourself."));
            }

            if (s.BatteryPercent is <= 15)
            {
                alerts.Add(new Alert(AlertLevel.Warning,
                    $"Battery is low ({s.BatteryPercent}%)",
                    "Plug in soon."));
            }
        }

        if (alerts.TrueForAll(a => a.Level != AlertLevel.Warning))
        {
            alerts.Insert(0, s.PluggedIn switch
            {
                true => new Alert(AlertLevel.Good, "Full performance",
                    "You're plugged in and nothing is holding your PC back."),
                false => new Alert(AlertLevel.Good, "Everything looks normal for running on battery",
                    "Power saving on battery is what your settings ask for."),
                _ => new Alert(AlertLevel.Good, "Everything looks normal",
                    "Nothing is holding your PC in a power-saving state."),
            });
        }

        return alerts;
    }

    /// <summary>Plugged-in settings that are below full performance, each as one plain sentence.
    /// Settings this PC doesn't have are skipped.</summary>
    public static IReadOnlyList<Limit> PerformanceLimits(PowerSnapshot s)
    {
        var limits = new List<Limit>();
        if (s.RefreshHz is int hz && s.MaxRefreshHz is int max && max > hz)
            limits.Add(new($"The screen runs at {hz} Hz but can do {max} Hz (Settings > System > Display > Advanced display).", false));
        switch (s.BoostPluggedIn)
        {
            case 0: limits.Add(new("Processor boost is off, so the processor never speeds up.", true)); break;
            case 3 or 4 or 6: limits.Add(new("Processor boost is set to an efficient mode, so it speeds up less.", true)); break;
        }
        switch (s.IntelGraphicsPluggedIn)
        {
            case 0: limits.Add(new("Intel graphics is on \"Maximum battery life\".", true)); break;
            case 1: limits.Add(new("Intel graphics is on \"Balanced\", not \"Maximum performance\".", true)); break;
        }
        if (s.PciePluggedIn is 1 or 2) limits.Add(new("PCI Express power saving is on, which can add small delays.", true));
        if (s.WifiPluggedIn is >= 1 and <= 3) limits.Add(new("Wi-Fi power saving is on, which can slow the connection.", true));
        if (s.VideoPluggedIn is 1 or 2) limits.Add(new("Video playback favours saving power over quality.", true));
        return limits;
    }

    /// <summary>One thing holding back performance. InAdvancedSettings = fixed in the power plan's advanced settings.</summary>
    public sealed record Limit(string Text, bool InAdvancedSettings);

    public static string Describe(PowerMode mode) => mode switch
    {
        PowerMode.BestPowerEfficiency => "Best power efficiency",
        PowerMode.Balanced => "Balanced",
        PowerMode.BestPerformance => "Best performance",
        PowerMode.NotUsed => "Not used by this plan",
        _ => "Unknown",
    };

    public static PowerMode ModeFromOverlay(Guid? overlay)
    {
        if (overlay is null) return PowerMode.Unknown;
        var g = overlay.Value;
        if (g == Guid.Empty) return PowerMode.Balanced;
        if (g == KnownGuids.OverlayBestEfficiency || g == KnownGuids.OverlayBetterBattery) return PowerMode.BestPowerEfficiency;
        if (g == KnownGuids.OverlayBestPerformance) return PowerMode.BestPerformance;
        if (g == KnownGuids.OverlayBalanced) return PowerMode.Balanced;
        return PowerMode.Unknown;
    }

    // ---- formatting helpers (public so tests can pin them down) ----

    public static string Duration(uint seconds)
    {
        // 0 means never; some PCs store "never" as a huge number (about 68 years) instead.
        if (seconds == 0 || seconds >= 365u * 24 * 3600) return "Never";
        if (seconds < 60) return $"{seconds} sec";
        uint minutes = seconds / 60;
        if (minutes < 60) return $"{minutes} min";
        uint h = minutes / 60, m = minutes % 60;
        string hours = h == 1 ? "1 hr" : $"{h} hrs";
        return m == 0 ? hours : $"{hours} {m} min";
    }

    public static string EnergySaverTrigger(uint percent) => percent switch
    {
        0 => "Never by itself",
        >= 100 => "Always",
        _ => $"Below {percent}% battery",
    };

    public static string TimeLeft(TimeSpan t)
    {
        if (t.TotalMinutes < 1) return "under a minute";
        int h = (int)t.TotalHours, m = t.Minutes;
        if (h == 0) return $"{m} min";
        return m == 0 ? $"{h} hr" : $"{h} hr {m} min";
    }
}

public static class KnownGuids
{
    // Power mode "overlays" (the slider in Settings > Power & battery).
    public static readonly Guid OverlayBestEfficiency = new("961cc777-2547-4f9d-8174-7d86181b8a7a");
    public static readonly Guid OverlayBetterBattery = new("3af9b8d9-7c97-431d-ad78-34a8bfea439f");
    public static readonly Guid OverlayBalanced = new("00000000-0000-0000-0000-000000000000");
    public static readonly Guid OverlayBestPerformance = new("ded574b5-45a0-4f42-8737-46345c09c238");
}
