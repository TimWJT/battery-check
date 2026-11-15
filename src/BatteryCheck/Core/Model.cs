using System;
using System.Collections.Generic;

namespace BatteryCheck.Core;

/// <summary>The Windows 11 "Power mode" picked in Settings > System > Power &amp; battery.</summary>
public enum PowerMode
{
    Unknown,
    BestPowerEfficiency,
    Balanced,
    BestPerformance,
    /// <summary>The active power plan isn't Balanced, so Windows doesn't use the slider.</summary>
    NotUsed,
}

/// <summary>One power setting, with its plugged-in and on-battery values already turned into words.</summary>
public sealed record SettingRow(string Group, string Name, string PluggedIn, string OnBattery, string? Hint = null)
{
    public bool ChangesWhenUnplugged => !string.Equals(PluggedIn, OnBattery, StringComparison.Ordinal);
}

/// <summary>Everything the app read in one pass. Null means "Windows didn't say".</summary>
public sealed record PowerSnapshot
{
    public DateTime ReadAt { get; init; } = DateTime.Now;

    public bool? PluggedIn { get; init; }
    public bool HasBattery { get; init; } = true;
    public int? BatteryPercent { get; init; }
    public bool Charging { get; init; }
    public TimeSpan? TimeLeft { get; init; }
    /// <summary>Positive = charging, negative = draining, in watts.</summary>
    public double? BatteryWatts { get; init; }
    public double? FullChargeWh { get; init; }

    public bool EnergySaverOn { get; init; }
    /// <summary>Battery % at which energy saver turns itself on (on battery). 100 = always on battery, 0 = never.</summary>
    public int? EnergySaverAutoOnBattery { get; init; }
    /// <summary>Same, but for when plugged in. 100 here means "Always use energy saver".</summary>
    public int? EnergySaverAutoPluggedIn { get; init; }

    public string PowerPlanName { get; init; } = "";
    public PowerMode ModePluggedIn { get; init; }
    public PowerMode ModeOnBattery { get; init; }
    public PowerMode ModeNow { get; init; }

    public int? CpuMaxPluggedIn { get; init; }

    public int? BrightnessPercent { get; init; }
    public int? RefreshHz { get; init; }
    public int? MaxRefreshHz { get; init; }

    public IReadOnlyList<SettingRow> Settings { get; init; } = Array.Empty<SettingRow>();
    public IReadOnlyList<string> ReadErrors { get; init; } = Array.Empty<string>();
}

public enum AlertLevel { Good, Info, Warning }

/// <summary>A message for the top of the window. Remind = also worth a pop-up notification.</summary>
public sealed record Alert(AlertLevel Level, string Title, string Detail, bool Remind = false);
