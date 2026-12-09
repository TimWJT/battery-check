using System;
using System.Linq;
using BatteryCheck.Core;
using Xunit;

namespace BatteryCheck.Tests;

public class AdviceTests
{
    private static PowerSnapshot PluggedIn(bool saver = false) => new()
    {
        PluggedIn = true, BatteryPercent = 80, Charging = true, EnergySaverOn = saver,
        ModePluggedIn = PowerMode.BestPerformance, ModeOnBattery = PowerMode.BestPowerEfficiency, ModeNow = PowerMode.BestPerformance,
        CpuMaxPluggedIn = 100, EnergySaverAutoPluggedIn = 0, EnergySaverAutoOnBattery = 100,
    };

    [Fact]
    public void Plugged_in_with_saver_off_is_all_good()
    {
        var alerts = Advice.Evaluate(PluggedIn());
        Assert.Equal(AlertLevel.Good, alerts[0].Level);
        Assert.DoesNotContain(alerts, a => a.Level == AlertLevel.Warning);
    }

    [Fact]
    public void Plugged_in_with_saver_on_warns_and_reminds()
    {
        var alerts = Advice.Evaluate(PluggedIn(saver: true));
        var warn = Assert.Single(alerts, a => a.Level == AlertLevel.Warning);
        Assert.True(warn.Remind);
        Assert.Contains("Energy saver is still on", warn.Title);
        Assert.DoesNotContain(alerts, a => a.Level == AlertLevel.Good);
    }

    [Fact]
    public void Saver_forcing_efficiency_does_not_double_warn()
    {
        var s = PluggedIn(saver: true) with { ModeNow = PowerMode.BestPowerEfficiency };
        Assert.Single(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning);
    }

    [Fact]
    public void Efficiency_mode_set_for_plugged_in_warns()
    {
        var s = PluggedIn() with { ModePluggedIn = PowerMode.BestPowerEfficiency };
        Assert.Contains(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning && a.Title.StartsWith("Power mode"));
    }

    [Fact]
    public void On_battery_with_saver_on_is_only_info()
    {
        var s = PluggedIn(saver: true) with { PluggedIn = false, Charging = false };
        var alerts = Advice.Evaluate(s);
        Assert.DoesNotContain(alerts, a => a.Level == AlertLevel.Warning);
        Assert.Contains(alerts, a => a.Level == AlertLevel.Info);
    }

    [Fact]
    public void Always_use_energy_saver_and_cpu_cap_are_flagged()
    {
        var s = PluggedIn() with { EnergySaverAutoPluggedIn = 100, CpuMaxPluggedIn = 70 };
        var titles = Advice.Evaluate(s).Where(a => a.Level == AlertLevel.Warning).Select(a => a.Title).ToList();
        Assert.Contains(titles, t => t.Contains("Always use energy saver"));
        Assert.Contains(titles, t => t.Contains("70%"));
    }

    [Fact]
    public void All_good_plugged_in_says_full_performance()
    {
        var s = PluggedIn() with { BoostPluggedIn = 2, IntelGraphicsPluggedIn = 2, PciePluggedIn = 0, WifiPluggedIn = 0, VideoPluggedIn = 0, RefreshHz = 165, MaxRefreshHz = 165 };
        var alerts = Advice.Evaluate(s);
        Assert.Equal("Full performance", alerts[0].Title);
        Assert.Empty(Advice.PerformanceLimits(s));
    }

    [Fact]
    public void Balanced_power_mode_plugged_in_warns_without_reminding()
    {
        var s = PluggedIn() with { ModePluggedIn = PowerMode.Balanced };
        var warn = Assert.Single(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning);
        Assert.Contains("Best performance", warn.Title);
        Assert.False(warn.Remind);
    }

    [Fact]
    public void Performance_limits_are_listed_in_one_warning()
    {
        var s = PluggedIn() with { BoostPluggedIn = 0, IntelGraphicsPluggedIn = 1, PciePluggedIn = 2, WifiPluggedIn = 3, VideoPluggedIn = 2, RefreshHz = 60, MaxRefreshHz = 165 };
        Assert.Equal(6, Advice.PerformanceLimits(s).Count);
        var warn = Assert.Single(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning);
        Assert.StartsWith("6 settings", warn.Title);
        Assert.Contains("165 Hz", warn.Detail);
        Assert.Contains("Change advanced power settings", warn.Detail);
    }

    [Fact]
    public void Missing_settings_and_battery_side_are_not_limits()
    {
        Assert.Empty(Advice.PerformanceLimits(PluggedIn())); // none of the settings exist on this PC
        var onBattery = PluggedIn() with { PluggedIn = false, BoostPluggedIn = 0, ModePluggedIn = PowerMode.Balanced };
        Assert.DoesNotContain(Advice.Evaluate(onBattery), a => a.Level == AlertLevel.Warning);
    }

    [Fact]
    public void Screen_only_limit_does_not_point_at_advanced_settings()
    {
        var s = PluggedIn() with { RefreshHz = 60, MaxRefreshHz = 120 };
        var warn = Assert.Single(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning);
        Assert.StartsWith("1 setting", warn.Title);
        Assert.DoesNotContain("advanced power settings", warn.Detail);
    }

    [Fact]
    public void Held_charge_is_explained_not_warned()
    {
        var s = PluggedIn() with { Charging = false, BatteryPercent = 79 };
        Assert.Contains(Advice.Evaluate(s), a => a.Level == AlertLevel.Info && a.Title.Contains("not charging"));
    }

    [Theory]
    [InlineData(0u, "Never")]
    [InlineData(30u, "30 sec")]
    [InlineData(300u, "5 min")]
    [InlineData(3600u, "1 hr")]
    [InlineData(5400u, "1 hr 30 min")]
    [InlineData(18000u, "5 hrs")]
    [InlineData(2147483520u, "Never")]
    [InlineData(uint.MaxValue, "Never")]
    public void Duration_reads_like_settings(uint seconds, string expected) => Assert.Equal(expected, Advice.Duration(seconds));

    [Theory]
    [InlineData(0u, "Never by itself")]
    [InlineData(20u, "Below 20% battery")]
    [InlineData(100u, "Always")]
    public void Energy_saver_trigger_text(uint v, string expected) => Assert.Equal(expected, Advice.EnergySaverTrigger(v));

    [Fact]
    public void Overlay_guids_map_to_modes()
    {
        Assert.Equal(PowerMode.BestPowerEfficiency, Advice.ModeFromOverlay(KnownGuids.OverlayBestEfficiency));
        Assert.Equal(PowerMode.BestPerformance, Advice.ModeFromOverlay(KnownGuids.OverlayBestPerformance));
        Assert.Equal(PowerMode.Balanced, Advice.ModeFromOverlay(Guid.Empty));
        Assert.Equal(PowerMode.Unknown, Advice.ModeFromOverlay(Guid.NewGuid()));
        Assert.Equal(PowerMode.Unknown, Advice.ModeFromOverlay(null));
    }
}

public class ReminderTests
{
    private static readonly Alert Saver = new(AlertLevel.Warning, "Energy saver is still on", "fix", Remind: true);

    [Fact]
    public void Waits_for_grace_then_reminds_then_repeats()
    {
        var r = new Reminder { Grace = TimeSpan.FromSeconds(20), RepeatEvery = TimeSpan.FromMinutes(30) };
        var t0 = new DateTime(2026, 11, 15, 12, 0, 0);

        Assert.Empty(r.Update(new[] { Saver }, t0));                       // first seen
        Assert.Empty(r.Update(new[] { Saver }, t0.AddSeconds(10)));        // still in grace
        Assert.Single(r.Update(new[] { Saver }, t0.AddSeconds(25)));       // reminds
        Assert.Empty(r.Update(new[] { Saver }, t0.AddMinutes(10)));        // not again yet
        Assert.Single(r.Update(new[] { Saver }, t0.AddMinutes(31)));       // repeats
    }

    [Fact]
    public void Fixing_it_resets_the_clock()
    {
        var r = new Reminder { Grace = TimeSpan.FromSeconds(20) };
        var t0 = DateTime.Now;
        r.Update(new[] { Saver }, t0);
        r.Update(Array.Empty<Alert>(), t0.AddSeconds(5));                  // Windows turned it off itself
        Assert.Empty(r.Update(new[] { Saver }, t0.AddSeconds(30)));        // new grace starts
    }

    [Fact]
    public void Non_remind_alerts_never_pop_up()
    {
        var r = new Reminder { Grace = TimeSpan.Zero };
        var info = new Alert(AlertLevel.Info, "x", "y");
        r.Update(new[] { info }, DateTime.Now);
        Assert.Empty(r.Update(new[] { info }, DateTime.Now.AddHours(1)));
    }
}
