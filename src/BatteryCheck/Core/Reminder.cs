using System;
using System.Collections.Generic;
using System.Linq;

namespace BatteryCheck.Core;

/// <summary>
/// Decides when to pop a notification. Waits a short grace period first, because Windows
/// itself needs a few seconds to switch energy saver off after you plug in. Then it reminds
/// once, and again every <see cref="RepeatEvery"/> while the problem is still there.
/// </summary>
public sealed class Reminder
{
    public TimeSpan Grace { get; init; } = TimeSpan.FromSeconds(20);
    public TimeSpan RepeatEvery { get; init; } = TimeSpan.FromMinutes(30);

    private readonly Dictionary<string, DateTime> _firstSeen = new();
    private readonly Dictionary<string, DateTime> _lastShown = new();

    /// <summary>Forgets everything seen so far, so the grace period starts over.</summary>
    public void Reset()
    {
        _firstSeen.Clear();
        _lastShown.Clear();
    }

    /// <summary>Returns the alerts that should pop up now (usually none).</summary>
    public IReadOnlyList<Alert> Update(IEnumerable<Alert> alerts, DateTime now)
    {
        var current = alerts.Where(a => a.Remind).ToList();
        var keys = current.Select(a => a.Title).ToHashSet();

        foreach (var gone in _firstSeen.Keys.Where(k => !keys.Contains(k)).ToList())
        {
            _firstSeen.Remove(gone);
            _lastShown.Remove(gone);
        }

        var due = new List<Alert>();
        foreach (var a in current)
        {
            if (!_firstSeen.TryGetValue(a.Title, out var first))
            {
                _firstSeen[a.Title] = now;
                continue;
            }
            if (now - first < Grace) continue;
            if (_lastShown.TryGetValue(a.Title, out var last) && now - last < RepeatEvery) continue;
            _lastShown[a.Title] = now;
            due.Add(a);
        }
        return due;
    }
}
