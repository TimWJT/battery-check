using System;
using BatteryCheck.Core;
using Xunit;

namespace BatteryCheck.Tests;

public class ReaderMathTests
{
    [Fact]
    public void Unknown_rate_sentinels_are_ignored()
    {
        Assert.Null(PowerReader.CombinedWatts(new[] { (0xFFFFFFFFL, 0xFFFFFFFFL) }));
        Assert.Equal(-12.5, PowerReader.CombinedWatts(new[] { (0xFFFFFFFFL, 12_500L) }));
        Assert.Null(PowerReader.CombinedWatts(Array.Empty<(long, long)>()));
    }

    [Fact]
    public void Battery_flag_unknown_is_not_no_battery()
    {
        Assert.Equal((true, false), PowerReader.BatteryFlags(255)); // Windows doesn't know
        Assert.Equal((false, false), PowerReader.BatteryFlags(128)); // no battery
        Assert.Equal((true, true), PowerReader.BatteryFlags(8 | 1)); // high + charging
        Assert.Equal((true, false), PowerReader.BatteryFlags(1));
    }

    [Fact]
    public void Two_batteries_add_up()
    {
        Assert.Equal(-20.0, PowerReader.CombinedWatts(new[] { (0L, 12_000L), (0L, 8_000L) }));
        Assert.Equal(30.0, PowerReader.CombinedWatts(new[] { (25_000L, 0L), (5_000L, 0L) }));
        Assert.Equal(0.0, PowerReader.CombinedWatts(new[] { (0L, 0L) }));
    }

    [Fact]
    public void Out_of_range_percentages_read_as_unknown()
    {
        Assert.Null(PowerReader.Percent(uint.MaxValue));
        Assert.Null(PowerReader.Percent(null));
        Assert.Equal(100, PowerReader.Percent(100));
        Assert.Equal(0, PowerReader.Percent(0));
    }

    [Fact]
    public void Plan_without_the_power_mode_slider_is_not_flagged()
    {
        var s = new PowerSnapshot
        {
            PluggedIn = true, BatteryPercent = 80, Charging = true, CpuMaxPluggedIn = 100,
            ModePluggedIn = PowerMode.NotUsed, ModeOnBattery = PowerMode.NotUsed, ModeNow = PowerMode.NotUsed,
        };
        Assert.DoesNotContain(Advice.Evaluate(s), a => a.Level == AlertLevel.Warning);
        Assert.Equal("Not used by this plan", Advice.Describe(PowerMode.NotUsed));
    }

    [Fact]
    public void Reminder_reset_restarts_the_grace_period()
    {
        var r = new Reminder();
        var alerts = new[] { new Alert(AlertLevel.Warning, "x", "y", Remind: true) };
        var t0 = new DateTime(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        Assert.Empty(r.Update(alerts, t0));
        Assert.Single(r.Update(alerts, t0.AddSeconds(25)));
        r.Reset();
        Assert.Empty(r.Update(alerts, t0.AddSeconds(30)));
        Assert.Single(r.Update(alerts, t0.AddSeconds(55)));
    }
}
