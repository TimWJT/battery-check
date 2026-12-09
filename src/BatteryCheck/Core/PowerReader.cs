using System;
using System.Collections.Generic;
using System.Linq;
using System.Management;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace BatteryCheck.Core;

/// <summary>
/// Reads power and battery state from Windows. READ-ONLY by design: it only calls
/// Get*/Read*/Enum* APIs, opens registry keys without write access, and runs WMI queries.
/// tests/ReadOnlyTests.cs scans this folder and fails the build if a write API ever appears.
/// </summary>
public static class PowerReader
{
    private sealed record SettingDef(string Group, string Name, Guid Sub, Guid Setting, Func<uint, string> Format, string? Hint = null);

    private static readonly Guid SubVideo = new("7516b95f-f776-4464-8c53-06167f40cc99");
    private static readonly Guid SubSleep = new("238c9fa8-0aad-41ed-83f4-97be242c8f20");
    private static readonly Guid SubProcessor = new("54533251-82be-4824-96c1-47b60b740d00");
    private static readonly Guid SubButtons = new("4f971e89-eebd-4455-a8de-9e59040e7347");
    private static readonly Guid SubDisk = new("0012ee47-9041-4b5d-9b77-535fba8b1442");
    private static readonly Guid SubPci = new("501a4d13-42af-4429-9fd1-a8218c268e20");
    private static readonly Guid SubUsb = new("2a737441-1930-4402-8d77-b2bebba308a3");
    private static readonly Guid SubWireless = new("19cbb8fa-5279-450e-9fac-8a3d5fedd0c1");
    private static readonly Guid SubMultimedia = new("9596fb26-9850-41fd-ac3e-f7c3c00afd4b");
    private static readonly Guid SubEnergySaver = new("de830923-a562-41af-a086-e3a2c6bad2da");

    private static readonly Guid SubIntelGraphics = new("44f3beca-a7c0-460e-9df2-bb8b99e0cba6");

    private static readonly Guid EsChargeLevel = new("e69653ca-cf7f-4f05-aa73-cb833fa90ad4");
    private static readonly Guid CpuMax = new("bc5038f7-23e0-4960-96da-33abaf5935ec");
    private static readonly Guid Boost = new("be337238-0d82-4146-a960-4f3749d470c7");
    private static readonly Guid IntelGraphicsPlan = new("3619c3f2-afb2-4afc-b0e9-e7fef372de36");
    private static readonly Guid PcieAspm = new("ee12f906-d277-404b-b6da-e5fa1a576df5");
    private static readonly Guid WifiSaving = new("12bbebe6-58d6-4636-95bb-3217ef867c1a");
    private static readonly Guid WhenPlayingVideo = new("34c7b99f-9a6d-4b3c-8dc7-b6693b78cef4");

    private static readonly string[] LidActions = { "Do nothing", "Sleep", "Hibernate", "Shut down" };
    private static readonly string[] ButtonActions = { "Do nothing", "Sleep", "Hibernate", "Shut down", "Turn off the display" };

    private static string Pct(uint v) => $"{v}%";
    private static string Pick(string[] names, uint v) => v < names.Length ? names[v] : $"Option {v}";

    private static readonly SettingDef[] Defs =
    {
        new("Energy saver", "Turns on by itself", SubEnergySaver, EsChargeLevel, Advice.EnergySaverTrigger,
            "\"Always\" on battery means energy saver comes on every time you unplug."),
        new("Energy saver", "How strict it is", SubEnergySaver, new("5c5bb349-ad29-4ee2-9d0b-2b25270f7a81"),
            v => v == 1 ? "Aggressive" : "Standard",
            "Aggressive limits more background work and visual effects."),
        new("Energy saver", "Screen brightness while it's on", SubEnergySaver, new("13d09884-f74e-474a-a852-b6bde8ad03a8"),
            v => $"{v}% of normal"),

        new("Screen and sleep", "Turn off the screen after", SubVideo, new("3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e"), Advice.Duration),
        new("Screen and sleep", "Dim the screen after", SubVideo, new("17aaa29b-8b43-4b94-aafe-35f64daaf1ee"), Advice.Duration),
        new("Screen and sleep", "Adaptive brightness", SubVideo, new("fbd9aa66-9553-4097-ba44-ed6e9d65eab8"), v => v == 0 ? "Off" : "On"),
        new("Screen and sleep", "Sleep after", SubSleep, new("29f6c1db-86da-48c5-9fdb-f2b67b1f44da"), Advice.Duration),
        new("Screen and sleep", "Hibernate after", SubSleep, new("9d7815a6-7ee4-497e-8888-515a05f02364"), Advice.Duration),
        new("Screen and sleep", "Closing the lid", SubButtons, new("5ca83367-6e45-459f-a27b-476b1d01c936"), v => Pick(LidActions, v)),
        new("Screen and sleep", "Pressing the power button", SubButtons, new("7648efa3-dd9c-4e3e-b566-50f929386280"), v => Pick(ButtonActions, v)),

        new("Speed", "Maximum processor speed", SubProcessor, CpuMax, Pct,
            "Below 100% caps how fast the processor can run."),
        new("Speed", "Minimum processor speed", SubProcessor, new("893dee8e-2bef-41e0-89c6-b55d0929964c"), Pct),
        new("Speed", "Processor boost", SubProcessor, Boost,
            v => Pick(new[] { "Off", "On", "Aggressive", "Efficient", "Efficient aggressive", "Aggressive at guaranteed", "Efficient aggressive at guaranteed" }, v),
            "Boost is the short burst of extra speed. Off makes the PC feel slower but cooler."),
        new("Speed", "Intel graphics", SubIntelGraphics, IntelGraphicsPlan,
            v => Pick(new[] { "Maximum battery life", "Balanced", "Maximum performance" }, v),
            "The built-in Intel graphics' own power plan."),
        new("Speed", "When playing video", SubMultimedia, WhenPlayingVideo,
            v => Pick(new[] { "Best quality", "Balanced", "Saves power" }, v)),
        new("Speed", "Video quality bias", SubMultimedia, new("10778347-1370-4ee0-8bbd-33bdacaade49"),
            v => v == 0 ? "Saves power" : "Best quality"),

        new("Devices", "Wi-Fi power saving", SubWireless, WifiSaving,
            v => Pick(new[] { "Off (fastest)", "Low", "Medium", "Maximum" }, v)),
        new("Devices", "USB power saving", SubUsb, new("48e6b7a6-50f5-4782-a5d4-53bb8f07e226"), v => v == 0 ? "Off" : "On"),
        new("Devices", "PCI Express power saving", SubPci, PcieAspm,
            v => Pick(new[] { "Off", "Moderate", "Maximum" }, v)),
        new("Devices", "Turn off hard disk after", SubDisk, new("6738e2c4-e8a5-4a42-b16a-e040e769756e"), Advice.Duration),
    };

    /// <summary>Highest believable battery charge/discharge rate, in mW. Anything above is a
    /// driver's "unknown" sentinel (0xFFFFFFFF, 0x80000000) rather than a real reading.</summary>
    internal const long MaxPlausibleRateMw = 500_000;

    private static readonly Guid BalancedPlan = new("381b4222-f694-41f0-9685-ff5bb260df2e");

    public static PowerSnapshot Read() => Read(full: true);

    /// <param name="full">False skips the screen and capacity reads, which only the
    /// visible window shows; the tray icon and reminders don't need them.</param>
    public static PowerSnapshot Read(bool full)
    {
        var errors = new List<string>();
        var snapshot = new PowerSnapshot();

        // 1. Plugged in, battery %, energy saver on/off.
        if (Native.GetSystemPowerStatus(out var ps))
        {
            bool? pluggedIn = ps.ACLineStatus switch { 0 => false, 1 => true, _ => null };
            var (hasBattery, charging) = BatteryFlags(ps.BatteryFlag);
            snapshot = snapshot with
            {
                PluggedIn = pluggedIn,
                HasBattery = hasBattery,
                BatteryPercent = ps.BatteryLifePercent <= 100 ? ps.BatteryLifePercent : null,
                Charging = charging,
                TimeLeft = ps.BatteryLifeTime > 0 && pluggedIn == false ? TimeSpan.FromSeconds(ps.BatteryLifeTime) : null,
                EnergySaverOn = ps.SystemStatusFlag == 1,
            };
        }
        else
        {
            errors.Add("Couldn't read battery status.");
        }

        // 2. Battery rate and capacity (WMI, may be missing on some PCs).
        try
        {
            var rates = new List<(long charge, long discharge, bool charging)>();
            using (var status = new ManagementObjectSearcher(@"root\wmi", "SELECT ChargeRate, DischargeRate, Charging, Discharging FROM BatteryStatus"))
            using (var results = status.Get())
            {
                foreach (ManagementObject o in results)
                {
                    using (o)
                    {
                        rates.Add((Convert.ToInt64(o["ChargeRate"] ?? 0L), Convert.ToInt64(o["DischargeRate"] ?? 0L),
                            o["Charging"] as bool? ?? false));
                    }
                }
            }
            if (rates.Count > 0)
            {
                snapshot = snapshot with
                {
                    BatteryWatts = CombinedWatts(rates.Select(r => (r.charge, r.discharge))),
                    Charging = snapshot.Charging || rates.Any(r => r.charging),
                };
            }

            if (full)
            {
                long totalMwh = 0;
                using var cap = new ManagementObjectSearcher(@"root\wmi", "SELECT FullChargedCapacity FROM BatteryFullChargedCapacity");
                using var capResults = cap.Get();
                foreach (ManagementObject o in capResults)
                {
                    using (o)
                    {
                        long mwh = Convert.ToInt64(o["FullChargedCapacity"] ?? 0L);
                        if (mwh > 0 && mwh < 10_000_000) totalMwh += mwh;
                    }
                }
                if (totalMwh > 0) snapshot = snapshot with { FullChargeWh = totalMwh / 1000.0 };
            }
        }
        catch (Exception)
        {
            // Desktops and some laptops don't expose these. Not worth an error line.
        }

        // 3. Power plan settings, plugged in vs on battery.
        IntPtr schemePtr = IntPtr.Zero;
        Guid? activeScheme = null;
        try
        {
            if (Native.PowerGetActiveScheme(IntPtr.Zero, out schemePtr) == 0 && schemePtr != IntPtr.Zero)
            {
                Guid scheme = Marshal.PtrToStructure<Guid>(schemePtr);
                activeScheme = scheme;
                var rows = new List<SettingRow>();
                foreach (var d in Defs)
                {
                    uint? ac = ReadIndex(scheme, d.Sub, d.Setting, ac: true);
                    uint? dc = ReadIndex(scheme, d.Sub, d.Setting, ac: false);
                    if (ac is null && dc is null) continue; // setting not present on this PC
                    rows.Add(new SettingRow(d.Group, d.Name,
                        ac is null ? "—" : d.Format(ac.Value),
                        dc is null ? "—" : d.Format(dc.Value),
                        d.Hint));
                }

                snapshot = snapshot with
                {
                    PowerPlanName = ReadSchemeName(scheme) ?? "Unknown plan",
                    Settings = rows,
                    EnergySaverAutoOnBattery = Percent(ReadIndex(scheme, SubEnergySaver, EsChargeLevel, ac: false)),
                    EnergySaverAutoPluggedIn = Percent(ReadIndex(scheme, SubEnergySaver, EsChargeLevel, ac: true)),
                    CpuMaxPluggedIn = Percent(ReadIndex(scheme, SubProcessor, CpuMax, ac: true)),
                    BoostPluggedIn = ReadIndex(scheme, SubProcessor, Boost, ac: true),
                    IntelGraphicsPluggedIn = ReadIndex(scheme, SubIntelGraphics, IntelGraphicsPlan, ac: true),
                    PciePluggedIn = ReadIndex(scheme, SubPci, PcieAspm, ac: true),
                    WifiPluggedIn = ReadIndex(scheme, SubWireless, WifiSaving, ac: true),
                    VideoPluggedIn = ReadIndex(scheme, SubMultimedia, WhenPlayingVideo, ac: true),
                };
            }
            else
            {
                errors.Add("Couldn't read the active power plan.");
            }
        }
        finally
        {
            if (schemePtr != IntPtr.Zero) Native.LocalFree(schemePtr);
        }

        // 4. Power mode slider: one value for plugged in, one for battery, and the one in use now.
        Guid? acOverlay = null, dcOverlay = null;
        using (var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes", writable: false))
        {
            if (key is not null)
            {
                acOverlay = ParseGuid(key.GetValue("ActiveOverlayAcPowerScheme") as string) ?? Guid.Empty;
                dcOverlay = ParseGuid(key.GetValue("ActiveOverlayDcPowerScheme") as string) ?? Guid.Empty;
            }
        }
        Guid? effective = null;
        try
        {
            if (Native.PowerGetEffectiveOverlayScheme(out var eff) == 0) effective = eff;
        }
        catch (EntryPointNotFoundException) { }
        // Windows 11 only applies the power mode slider on the Balanced plan. Under any other
        // plan the stored slider values are leftovers, so don't report (or warn about) them.
        snapshot = activeScheme is Guid plan && plan != BalancedPlan
            ? snapshot with { ModePluggedIn = PowerMode.NotUsed, ModeOnBattery = PowerMode.NotUsed, ModeNow = PowerMode.NotUsed }
            : snapshot with
            {
                ModePluggedIn = Advice.ModeFromOverlay(acOverlay),
                ModeOnBattery = Advice.ModeFromOverlay(dcOverlay),
                ModeNow = Advice.ModeFromOverlay(effective ?? (snapshot.PluggedIn == false ? dcOverlay : acOverlay)),
            };

        // 5. Screen: brightness and refresh rate (window only).
        if (!full)
        {
            return snapshot with { ReadErrors = errors, ReadAt = DateTime.Now };
        }
        try
        {
            using var b = new ManagementObjectSearcher(@"root\wmi", "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active = TRUE");
            using var bResults = b.Get();
            int? best = null;
            foreach (ManagementObject o in bResults)
            {
                using (o)
                {
                    int v = Convert.ToInt32(o["CurrentBrightness"]);
                    best = best is null ? v : Math.Max(best.Value, v);
                }
            }
            if (best is not null) snapshot = snapshot with { BrightnessPercent = best };
        }
        catch (Exception) { /* external monitors have no WMI brightness */ }

        (int? now, int? max) = ReadRefresh();
        snapshot = snapshot with { RefreshHz = now, MaxRefreshHz = max, ReadErrors = errors, ReadAt = DateTime.Now };
        return snapshot;
    }

    private static uint? ReadIndex(Guid scheme, Guid sub, Guid setting, bool ac)
    {
        uint result = ac
            ? Native.PowerReadACValueIndex(IntPtr.Zero, ref scheme, ref sub, ref setting, out uint v)
            : Native.PowerReadDCValueIndex(IntPtr.Zero, ref scheme, ref sub, ref setting, out v);
        return result == 0 ? v : null;
    }

    private static string? ReadSchemeName(Guid scheme)
    {
        uint size = 0;
        if (Native.PowerReadFriendlyName(IntPtr.Zero, ref scheme, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, ref size) != 0 || size == 0)
            return null;
        IntPtr buffer = Marshal.AllocHGlobal((int)size);
        try
        {
            if (Native.PowerReadFriendlyName(IntPtr.Zero, ref scheme, IntPtr.Zero, IntPtr.Zero, buffer, ref size) != 0) return null;
            return Marshal.PtrToStringUni(buffer);
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
    }

    // The list of display modes only changes with the screen, so the fastest rate for a
    // resolution is worked out once instead of walking every mode on each 5-second read.
    private static readonly object RefreshLock = new();
    private static (int w, int h, int max)? _maxRefreshCache;

    private static (int? now, int? max) ReadRefresh()
    {
        var mode = new Native.DEVMODE { dmSize = (short)Marshal.SizeOf<Native.DEVMODE>() };
        if (!Native.EnumDisplaySettings(null, Native.ENUM_CURRENT_SETTINGS, ref mode)) return (null, null);
        int now = mode.dmDisplayFrequency, w = mode.dmPelsWidth, h = mode.dmPelsHeight;

        int max;
        lock (RefreshLock)
        {
            if (_maxRefreshCache is (int cw, int ch, int cmax) && cw == w && ch == h)
            {
                max = cmax;
            }
            else
            {
                max = 0;
                var probe = new Native.DEVMODE { dmSize = (short)Marshal.SizeOf<Native.DEVMODE>() };
                for (int i = 0; i <= 2000 && Native.EnumDisplaySettings(null, i, ref probe); i++)
                {
                    if (probe.dmPelsWidth == w && probe.dmPelsHeight == h) max = Math.Max(max, probe.dmDisplayFrequency);
                }
                _maxRefreshCache = (w, h, max);
            }
        }
        max = Math.Max(max, now);
        return (now > 1 ? now : null, max > 1 ? max : null);
    }

    /// <summary>Reads GetSystemPowerStatus' BatteryFlag. 255 means Windows doesn't know, so it's
    /// treated as "has a battery, not known to be charging" rather than "no battery".</summary>
    internal static (bool hasBattery, bool charging) BatteryFlags(byte flag) =>
        flag == 255 ? (true, false) : ((flag & 128) == 0, (flag & 8) != 0);

    /// <summary>Combines every battery's rate into watts: positive = charging, negative = draining.
    /// Rates the driver marks unknown are skipped; null when no battery gave a usable rate.</summary>
    internal static double? CombinedWatts(IEnumerable<(long chargeMw, long dischargeMw)> batteries)
    {
        long net = 0;
        bool any = false;
        foreach (var (charge, discharge) in batteries)
        {
            bool chargeOk = charge >= 0 && charge <= MaxPlausibleRateMw;
            bool dischargeOk = discharge >= 0 && discharge <= MaxPlausibleRateMw;
            if (!chargeOk && !dischargeOk) continue;
            any = true;
            if (chargeOk && charge > 0) net += charge;
            else if (dischargeOk && discharge > 0) net -= discharge;
        }
        return any ? net / 1000.0 : null;
    }

    /// <summary>A power setting percentage, or null when the stored value isn't one (e.g. 0xFFFFFFFF).</summary>
    internal static int? Percent(uint? v) => v is uint x && x <= 100 ? (int)x : null;

    internal static Guid? ParseGuid(string? s) => Guid.TryParse(s, out var g) ? g : null;
}

internal static class Native
{
    public const int ENUM_CURRENT_SETTINGS = -1;

    [StructLayout(LayoutKind.Sequential)]
    public struct SYSTEM_POWER_STATUS
    {
        public byte ACLineStatus;
        public byte BatteryFlag;
        public byte BatteryLifePercent;
        public byte SystemStatusFlag;
        public int BatteryLifeTime;
        public int BatteryFullLifeTime;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DEVMODE
    {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
        public short dmSpecVersion;
        public short dmDriverVersion;
        public short dmSize;
        public short dmDriverExtra;
        public int dmFields;
        public int dmPositionX;
        public int dmPositionY;
        public int dmDisplayOrientation;
        public int dmDisplayFixedOutput;
        public short dmColor;
        public short dmDuplex;
        public short dmYResolution;
        public short dmTTOption;
        public short dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
        public short dmLogPixels;
        public int dmBitsPerPel;
        public int dmPelsWidth;
        public int dmPelsHeight;
        public int dmDisplayFlags;
        public int dmDisplayFrequency;
        public int dmICMMethod;
        public int dmICMIntent;
        public int dmMediaType;
        public int dmDitherType;
        public int dmReserved1;
        public int dmReserved2;
        public int dmPanningWidth;
        public int dmPanningHeight;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool GetSystemPowerStatus(out SYSTEM_POWER_STATUS status);

    [DllImport("kernel32.dll")]
    public static extern IntPtr LocalFree(IntPtr mem);

    [DllImport("powrprof.dll")]
    public static extern uint PowerGetActiveScheme(IntPtr userRootPowerKey, out IntPtr activePolicyGuid);

    [DllImport("powrprof.dll")]
    public static extern uint PowerReadACValueIndex(IntPtr rootPowerKey, ref Guid schemeGuid, ref Guid subGroupGuid, ref Guid settingGuid, out uint value);

    [DllImport("powrprof.dll")]
    public static extern uint PowerReadDCValueIndex(IntPtr rootPowerKey, ref Guid schemeGuid, ref Guid subGroupGuid, ref Guid settingGuid, out uint value);

    [DllImport("powrprof.dll")]
    public static extern uint PowerReadFriendlyName(IntPtr rootPowerKey, ref Guid schemeGuid, IntPtr subGroupGuid, IntPtr settingGuid, IntPtr buffer, ref uint bufferSize);

    [DllImport("powrprof.dll")]
    public static extern uint PowerGetEffectiveOverlayScheme(out Guid effectiveOverlayGuid);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern bool EnumDisplaySettings(string? deviceName, int modeNum, ref DEVMODE devMode);
}
