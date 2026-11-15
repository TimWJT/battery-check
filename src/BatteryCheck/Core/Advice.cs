using System;
using System.Collections.Generic;

namespace BatteryCheck.Core;

/// <summary>Turns a snapshot into plain-English alerts. No Windows calls here, so it is fully testable.</summary>
public static class Advice
{
    public const string EnergySaverFix = "Turn it off: press Win + A and click Energy saver.";
    public const string PowerModeFix = "Change it in Settings > System > Power & battery > Power mode.";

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
            string where = s.PluggedIn switch
            {
                true => "for plugged in",
                false => "for running on battery",
                _ => "",
            };
            alerts.Insert(0, new Alert(AlertLevel.Good,
                $"Everything looks normal {where}".TrimEnd(),
                "Nothing is holding your PC in a power-saving state."));
        }

        return alerts;
    }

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
