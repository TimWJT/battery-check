using System;
using System.IO;
using System.Linq;
using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;
using BatteryCheck.Core;
using Xunit;

namespace BatteryCheck.Tests;

/// <summary>
/// The app's one promise: it never changes your PC. These tests scan the source for any API
/// that could write power settings, the registry or WMI, or run commands.
/// </summary>
public class ReadOnlyTests
{
    private static string SrcDir([CallerFilePath] string here = "") =>
        Path.GetFullPath(Path.Combine(Path.GetDirectoryName(here)!, "..", "..", "src", "BatteryCheck"));

    private static readonly string[] Forbidden =
    {
        @"\bPowerWrite\w*", @"\bPowerSetActive\w*", @"\bPowerApply\w*", @"\bPowerDelete\w*", @"\bPowerDuplicate\w*",
        @"\bPowerImport\w*", @"\bPowerCreate\w*", @"\bPowerRestore\w*", @"\bPowerReplace\w*", @"\bPowerSetActiveOverlayScheme\b",
        @"\bSetSuspendState\b", @"\bSetThreadExecutionState\b", @"\bSetValue\s*\(", @"\bCreateSubKey\b", @"\bDeleteSubKey\w*",
        @"\bDeleteValue\b", @"writable:\s*true", @"\bInvokeMethod\b", @"\.Put\s*\(", @"powercfg", @"\bRegistryKeyPermissionCheck\.ReadWrite",
        @"\bFile\.Write\w*", @"\bFile\.Create\b", @"\bFile\.Delete\b", @"\bStreamWriter\b",
        @"\bFile\.Append\w*", @"\bFile\.(Copy|Move|Replace|Open|OpenWrite)\b", @"\bFileStream\b",
        @"\bDirectory\.(CreateDirectory|Delete|Move)\b", @"\bChangeDisplaySettings\w*", @"\bSetSystemPowerState\b",
        @"\bWmiSetBrightness\b", @"\bSystemParametersInfo\b",
    };

    [Fact]
    public void Source_contains_no_write_apis()
    {
        var files = Directory.EnumerateFiles(SrcDir(), "*.cs", SearchOption.AllDirectories)
            .Where(f => !f.Contains($"{Path.DirectorySeparatorChar}obj{Path.DirectorySeparatorChar}") &&
                        !f.Contains($"{Path.DirectorySeparatorChar}bin{Path.DirectorySeparatorChar}"))
            .ToList();
        Assert.NotEmpty(files);

        var hits = (from f in files
                    from line in File.ReadAllLines(f).Select((text, i) => (text, i))
                    from pattern in Forbidden
                    where Regex.IsMatch(line.text, pattern)
                    select $"{Path.GetFileName(f)}:{line.i + 1}: {line.text.Trim()}").ToList();

        Assert.True(hits.Count == 0, "Write API found:\n" + string.Join("\n", hits));
    }

    [Fact]
    public void Only_process_started_is_the_settings_page()
    {
        var starts = Directory.EnumerateFiles(SrcDir(), "*.cs", SearchOption.AllDirectories)
            .SelectMany(File.ReadAllLines)
            .Where(l => l.Contains("Process.Start") || l.Contains("ProcessStartInfo") || l.Contains("new Process"))
            .ToList();
        Assert.All(starts, l => Assert.Contains("\"ms-settings:", l));
    }

    [Fact]
    public void Reading_this_pc_works_and_changes_nothing()
    {
        // Real read on the machine running the tests. Read twice: the second must not differ
        // in the plan settings, which also shows the first read didn't alter anything.
        var a = PowerReader.Read();
        var b = PowerReader.Read();
        Assert.Equal(a.Settings.Select(r => r.PluggedIn + "|" + r.OnBattery), b.Settings.Select(r => r.PluggedIn + "|" + r.OnBattery));
        Assert.Equal(a.ModePluggedIn, b.ModePluggedIn);
        Assert.Equal(a.ModeOnBattery, b.ModeOnBattery);
    }
}
