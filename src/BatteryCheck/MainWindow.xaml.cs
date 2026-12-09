using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using BatteryCheck.Core;
using Microsoft.Win32;

namespace BatteryCheck;

public partial class MainWindow : Window
{
    // Every 5 seconds while the window is open; every 30 while it's only in the tray,
    // where a plug/unplug still triggers an instant re-read.
    private static readonly TimeSpan VisibleInterval = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan HiddenInterval = TimeSpan.FromSeconds(30);
    private readonly DispatcherTimer _timer = new() { Interval = VisibleInterval };
    private readonly Reminder _reminder = new();
    private readonly TrayIcon _tray = new();
    private PowerSnapshot? _last;
    private bool _reading;
    private bool _quitting;
    private bool _toldAboutTray;

    public MainWindow(bool startHidden)
    {
        InitializeComponent();
        _toldAboutTray = startHidden;
        // Closing the window quits, unless it was started in the tray (--tray) for reminders.
        RemindCheck.IsChecked = startHidden;
        FitToScreen();

        _tray.OpenRequested += ShowFromTray;
        _tray.QuitRequested += Quit;

        _timer.Tick += async (_, _) => await RefreshAsync();
        _timer.Start();
        SystemEvents.PowerModeChanged += OnPowerModeChanged;

        SourceInitialized += (_, _) => ApplyTitleBarTheme(App.IsDark);
        SizeChanged += (_, _) => TilesGrid.Columns = ActualWidth > 780 ? 3 : 2;
        Loaded += async (_, _) => await RefreshAsync();
        IsVisibleChanged += (_, _) => _timer.Interval = IsVisible ? VisibleInterval : HiddenInterval;
        if (startHidden) _timer.Interval = HiddenInterval;
        if (startHidden) _ = RefreshAsync();
    }

    /// <summary>On small or zoomed-in laptop screens the default 860x900 window is taller than
    /// the screen, and centring it pushes the title bar off the top. Shrink it to fit instead.</summary>
    private void FitToScreen()
    {
        var area = SystemParameters.WorkArea;
        if (area.Width <= 0 || area.Height <= 0) return;
        Width = Math.Max(MinWidth, Math.Min(Width, area.Width - 20));
        Height = Math.Max(MinHeight, Math.Min(Height, area.Height - 20));
    }

    private void OnPowerModeChanged(object? sender, PowerModeChangedEventArgs e)
    {
        // Going to sleep: nothing to read.
        if (e.Mode == PowerModes.Suspend) return;
        Dispatcher.InvokeAsync(async () =>
        {
            // After waking, give Windows the same grace period as after plugging in.
            if (e.Mode == PowerModes.Resume) _reminder.Reset();
            // Plugging in / unplugging: re-read straight away instead of waiting for the timer.
            await RefreshAsync();
        });
    }

    public void ShowFromTray()
    {
        Show();
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Activate();
        _ = RefreshAsync();
    }

    /// <summary>Removes the tray icon and exits. Also used when Windows signs out or shuts down.</summary>
    internal void Quit()
    {
        if (_quitting) return;
        _quitting = true;
        _timer.Stop();
        SystemEvents.PowerModeChanged -= OnPowerModeChanged;
        _tray.Dispose();
        Application.Current.Shutdown();
    }

    protected override void OnClosing(CancelEventArgs e)
    {
        if (!_quitting && RemindCheck.IsChecked == true)
        {
            e.Cancel = true;
            Hide();
            if (!_toldAboutTray)
            {
                _toldAboutTray = true;
                _tray.NotifyInfo("Battery Check is still running",
                    "It's in the tray (by the clock) and will remind you if energy saver stays on when you plug in. Right-click the battery icon to quit.");
            }
            return;
        }
        base.OnClosing(e);
        if (!_quitting) Quit();
    }

    private async Task RefreshAsync()
    {
        if (_reading || _quitting) return;
        _reading = true;
        // Only the window shows the screen and capacity tiles, so skip those reads while hidden.
        bool full = IsVisible;
        bool again = false;
        try
        {
            var snapshot = await Task.Run(() => PowerReader.Read(full));
            if (_quitting) return;
            var alerts = Advice.Evaluate(snapshot);
            if (full)
            {
                _last = snapshot;
                Render(snapshot, alerts);
            }
            else
            {
                // The window opened while a tray-only read was running: read again in full.
                again = IsVisible;
            }

            bool warn = alerts.Any(a => a.Level == AlertLevel.Warning);
            _tray.SetState(warn, snapshot.BatteryPercent, TrayText(snapshot, alerts));

            if (RemindCheck.IsChecked == true)
            {
                foreach (var due in _reminder.Update(alerts, DateTime.UtcNow))
                    _tray.Notify(due.Title, due.Detail);
            }
        }
        catch (Exception ex)
        {
            if (!_quitting) UpdatedText.Text = "Couldn't read settings: " + ex.Message;
        }
        finally
        {
            _reading = false;
        }
        if (again) await RefreshAsync();
    }

    private static string TrayText(PowerSnapshot s, IReadOnlyList<Alert> alerts)
    {
        var warn = alerts.FirstOrDefault(a => a.Level == AlertLevel.Warning);
        if (warn is not null) return warn.Title;
        string where = s.PluggedIn switch { true => "Plugged in", false => "On battery", _ => "Power source unknown" };
        string saver = s.EnergySaverOn ? "saver on" : "saver off";
        return s.BatteryPercent is int p ? $"{where} · {p}% · {saver}" : $"{where} · {saver}";
    }

    // ---------------- rendering ----------------

    private void Render(PowerSnapshot s, IReadOnlyList<Alert> alerts)
    {
        HeadlineText.Text = s.PluggedIn switch { true => "Plugged in", false => "On battery", _ => "Power source unknown" };
        var sub = new List<string>();
        if (s.HasBattery && s.BatteryPercent is int pct)
        {
            string state = s.PluggedIn == true ? (s.Charging ? "charging" : "not charging") : "draining";
            sub.Add($"{pct}% · {state}");
            if (s.TimeLeft is TimeSpan t) sub.Add($"about {Advice.TimeLeft(t)} left");
        }
        sub.Add($"Energy saver {(s.EnergySaverOn ? "ON" : "off")}");
        sub.Add($"Power mode: {Advice.Describe(s.ModeNow)}");
        SublineText.Text = string.Join("   ·   ", sub);

        RenderAlerts(alerts);
        RenderTiles(s);
        RenderTable(s);
        RenderExplainer(s);

        UpdatedText.Text = $"Updated {s.ReadAt:h:mm:ss tt}. Checks again every 5 seconds (30 in the tray) and the moment you plug in or unplug."
            + (s.ReadErrors.Count > 0 ? "  " + string.Join(" ", s.ReadErrors) : "");
    }

    private void RenderAlerts(IReadOnlyList<Alert> alerts)
    {
        AlertsPanel.Children.Clear();
        foreach (var a in alerts)
        {
            var (bg, fg, mark) = a.Level switch
            {
                AlertLevel.Warning => ("WarnBg", "WarnFg", "!"),
                AlertLevel.Info => ("InfoBg", "InfoFg", "i"),
                _ => ("GoodBg", "GoodFg", "✓"),
            };

            var badge = new Border
            {
                Width = 30, Height = 30, CornerRadius = new CornerRadius(15),
                Background = Brush(fg), VerticalAlignment = VerticalAlignment.Top, Margin = new Thickness(0, 1, 14, 0),
                Child = new TextBlock
                {
                    Text = mark, FontWeight = FontWeights.Bold, FontSize = 16,
                    Foreground = Brush("Card"), HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center,
                },
            };
            var text = new StackPanel();
            text.Children.Add(new TextBlock { Text = a.Title, FontSize = 17, FontWeight = FontWeights.SemiBold, Foreground = Brush(fg), TextWrapping = TextWrapping.Wrap });
            text.Children.Add(new TextBlock { Text = a.Detail, Foreground = Brush("Text"), Margin = new Thickness(0, 3, 0, 0), TextWrapping = TextWrapping.Wrap });

            var row = new DockPanel();
            DockPanel.SetDock(badge, Dock.Left);
            row.Children.Add(badge);
            row.Children.Add(text);

            AlertsPanel.Children.Add(new Border
            {
                Background = Brush(bg), CornerRadius = new CornerRadius(10),
                Padding = new Thickness(16, 14, 16, 14), Margin = new Thickness(0, 0, 0, 10), Child = row,
            });
        }
    }

    private void RenderTiles(PowerSnapshot s)
    {
        TilesGrid.Children.Clear();

        Tile("Power source", s.PluggedIn switch { true => "Plugged in", false => "Battery", _ => "Unknown" },
            s.PluggedIn switch { true => "Using the charger", false => "Unplugged", _ => "Windows didn't say" });

        if (s.HasBattery)
        {
            string detail = s.BatteryWatts switch
            {
                > 0.05 => $"Charging at {s.BatteryWatts:0.0} W",
                < -0.05 => $"Using {-s.BatteryWatts:0.0} W",
                null => s.Charging ? "Charging" : "",
                _ => s.PluggedIn == true && !s.Charging ? "Holding (not charging)" : "",
            };
            if (s.FullChargeWh is double wh) detail += (detail.Length > 0 ? " · " : "") + $"{wh:0.#} Wh when full";
            Tile("Battery", s.BatteryPercent is int p ? $"{p}%" : "—", detail);
        }

        Tile("Energy saver", s.EnergySaverOn ? "On" : "Off",
            s.EnergySaverAutoOnBattery is int t ? "On battery: " + Advice.EnergySaverTrigger((uint)t).ToLowerInvariant() : "",
            highlight: s.EnergySaverOn && s.PluggedIn == true);

        Tile("Power mode", Advice.Describe(s.ModeNow),
            $"Plugged in: {Advice.Describe(s.ModePluggedIn)} · Battery: {Advice.Describe(s.ModeOnBattery)}",
            highlight: s.PluggedIn == true && s.ModePluggedIn == PowerMode.BestPowerEfficiency);

        Tile("Screen", s.BrightnessPercent is int b ? $"{b}% bright" : "—",
            s.RefreshHz is int hz ? (s.MaxRefreshHz is int max && max > hz ? $"{hz} Hz (can do {max} Hz)" : $"{hz} Hz refresh rate") : "",
            highlight: s.PluggedIn == true && s.RefreshHz < s.MaxRefreshHz);

        Tile("Power plan", s.PowerPlanName, "Control Panel > Power Options");
    }

    private void Tile(string label, string value, string detail, bool highlight = false)
    {
        var panel = new StackPanel();
        panel.Children.Add(new TextBlock { Text = label, Foreground = Brush("Sub"), FontSize = 13 });
        panel.Children.Add(new TextBlock
        {
            Text = value, FontSize = 22, FontWeight = FontWeights.SemiBold, Margin = new Thickness(0, 2, 0, 2),
            Foreground = highlight ? Brush("WarnFg") : Brush("Text"), TextTrimming = TextTrimming.CharacterEllipsis,
        });
        if (detail.Length > 0)
            panel.Children.Add(new TextBlock { Text = detail, Foreground = Brush("Sub"), FontSize = 13, TextWrapping = TextWrapping.Wrap });

        TilesGrid.Children.Add(new Border
        {
            Background = highlight ? Brush("WarnBg") : Brush("Card"),
            BorderBrush = Brush("Border"), BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(10),
            Padding = new Thickness(16, 12, 16, 14), Margin = new Thickness(0, 0, 10, 10), Child = panel,
        });
    }

    private void RenderTable(PowerSnapshot s)
    {
        bool showAll = ShowAllCheck.IsChecked == true;
        var rows = s.Settings.Where(r => showAll || r.ChangesWhenUnplugged).ToList();
        int changing = s.Settings.Count(r => r.ChangesWhenUnplugged);

        bool modeChanges = s.ModePluggedIn != s.ModeOnBattery;
        TableIntro.Text = changing == 0
            ? (modeChanges
                ? "Only the power mode changes when you unplug. The highlighted column is the one in use now."
                : "Nothing below differs between plugged in and battery.")
            : $"{changing} power plan setting{(changing == 1 ? "" : "s")} switch{(changing == 1 ? "es" : "")} when you unplug{(modeChanges ? ", plus the power mode" : "")}. The highlighted column is the one in use now.";

        var g = SettingsTable;
        g.Children.Clear();
        g.RowDefinitions.Clear();
        g.ColumnDefinitions.Clear();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(190) });
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(190) });

        int nowCol = s.PluggedIn == false ? 2 : 1;
        int r = 0;

        void AddRow() => g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        void Put(UIElement e, int row, int col) { Grid.SetRow(e, row); Grid.SetColumn(e, col); g.Children.Add(e); }

        // Column backgrounds for the side in use now (added first so they sit behind the text).
        var nowBand = new Border { Background = Brush("NowBg"), Opacity = 0.55, CornerRadius = new CornerRadius(6), Margin = new Thickness(2, 0, 2, 0) };

        AddRow();
        Put(Header("Setting"), r, 0);
        Put(Header(nowCol == 1 ? "Plugged in (now)" : "Plugged in"), r, 1);
        Put(Header(nowCol == 2 ? "On battery (now)" : "On battery"), r, 2);
        r++;

        // Power mode is not part of the plan, but it's the main thing that switches, so show it first.
        var modeRow = new SettingRow("Power mode", "Power mode", Advice.Describe(s.ModePluggedIn), Advice.Describe(s.ModeOnBattery),
            "The slider in Settings > Power & battery. Best power efficiency slows the PC to save battery.");
        var all = new List<SettingRow>();
        if (showAll || modeRow.ChangesWhenUnplugged) all.Add(modeRow);
        all.AddRange(rows);

        string? group = null;
        foreach (var row in all)
        {
            if (row.Group != group)
            {
                group = row.Group;
                AddRow();
                Put(new TextBlock
                {
                    Text = group.ToUpperInvariant(), FontSize = 12, FontWeight = FontWeights.SemiBold, Foreground = Brush("Sub"),
                    Margin = new Thickness(18, 12, 0, 4),
                }, r, 0);
                r++;
            }

            AddRow();
            var name = new StackPanel { Margin = new Thickness(18, 8, 12, 8) };
            var title = new WrapPanel();
            title.Children.Add(new TextBlock { Text = row.Name, VerticalAlignment = VerticalAlignment.Center });
            if (row.ChangesWhenUnplugged)
            {
                title.Children.Add(new Border
                {
                    Background = Brush("ChangeBg"), CornerRadius = new CornerRadius(9), Padding = new Thickness(8, 1, 8, 2), Margin = new Thickness(8, 0, 0, 0),
                    Child = new TextBlock { Text = "changes", FontSize = 12, Foreground = Brush("ChangeFg"), FontWeight = FontWeights.SemiBold },
                });
            }
            name.Children.Add(title);
            if (row.Hint is not null)
                name.Children.Add(new TextBlock { Text = row.Hint, FontSize = 12.5, Foreground = Brush("Sub"), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 0) });
            Put(name, r, 0);

            Put(Cell(row.PluggedIn, row.ChangesWhenUnplugged, nowCol == 1), r, 1);
            Put(Cell(row.OnBattery, row.ChangesWhenUnplugged, nowCol == 2), r, 2);

            var line = new Border { BorderBrush = Brush("Border"), BorderThickness = new Thickness(0, 1, 0, 0), Margin = new Thickness(18, 0, 18, 0) };
            Grid.SetColumnSpan(line, 3);
            Put(line, r, 0);
            r++;
        }

        if (all.Count == 0)
        {
            AddRow();
            var none = new TextBlock { Text = "Nothing changes when you unplug.", Foreground = Brush("Sub"), Margin = new Thickness(18, 10, 18, 12) };
            Grid.SetColumnSpan(none, 3);
            Put(none, r, 0);
            r++;
        }

        Grid.SetRowSpan(nowBand, Math.Max(1, r));
        Put(nowBand, 0, nowCol);
        Panel.SetZIndex(nowBand, -1);
    }

    private TextBlock Header(string text) => new()
    {
        Text = text, FontWeight = FontWeights.SemiBold, Margin = new Thickness(18, 12, 12, 6), Foreground = Brush("Text"),
    };

    private TextBlock Cell(string text, bool changes, bool now) => new()
    {
        Text = text, Margin = new Thickness(18, 8, 12, 8), VerticalAlignment = VerticalAlignment.Top, TextWrapping = TextWrapping.Wrap,
        FontWeight = changes ? FontWeights.SemiBold : FontWeights.Normal,
        Foreground = changes ? Brush("Text") : Brush("Sub"),
    };

    private void RenderExplainer(PowerSnapshot s)
    {
        SaverExplainer.Children.Clear();
        string dim = s.Settings.FirstOrDefault(r => r.Name == "Screen brightness while it's on")?.OnBattery ?? "a lower level";
        string trigger = s.EnergySaverAutoOnBattery is int t ? Advice.EnergySaverTrigger((uint)t) : "unknown";
        var lines = new[]
        {
            $"Dims the screen to {dim} brightness.",
            "Limits apps working in the background, and some syncing and notifications.",
            "Switches the power mode to save power, which makes the PC feel slower.",
            "Turns off some visual effects like transparency.",
            trigger == "Always"
                ? "Your setting: it comes on every time you unplug, and should go off by itself when you plug back in. If you turned it on yourself (Win + A), you have to turn it off yourself too."
                : $"Your setting on battery: {trigger.ToLowerInvariant()}. If you turn it on yourself (Win + A), it stays on until you turn it off.",
        };
        foreach (var l in lines)
        {
            var dp = new DockPanel { Margin = new Thickness(0, 3, 0, 3) };
            var dot = new TextBlock { Text = "•", Foreground = Brush("Sub"), Margin = new Thickness(0, 0, 10, 0) };
            DockPanel.SetDock(dot, Dock.Left);
            dp.Children.Add(dot);
            dp.Children.Add(new TextBlock { Text = l, TextWrapping = TextWrapping.Wrap });
            SaverExplainer.Children.Add(dp);
        }
        SaverExplainer.Children.Add(new TextBlock
        {
            Text = "Windows doesn't publish an exact list, so this is the general picture. Laptop makers' apps (like Lenovo Vantage) can have their own battery modes, which this app can't see.",
            Foreground = Brush("Sub"), FontSize = 12.5, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 0),
        });
    }

    private Brush Brush(string key) => (Brush)FindResource(key);

    // ---------------- buttons ----------------

    private void OpenSettings_Click(object sender, RoutedEventArgs e)
    {
        // Only opens the Settings page; the user makes any change themselves.
        try
        {
            using var _ = Process.Start(new ProcessStartInfo("ms-settings:powersleep") { UseShellExecute = true });
        }
        catch (Exception ex)
        {
            MessageBox.Show(this, "Couldn't open Settings: " + ex.Message + "\n\nOpen it yourself: Settings > System > Power & battery.",
                "Battery Check", MessageBoxButton.OK, MessageBoxImage.Information);
        }
    }

    private async void Refresh_Click(object sender, RoutedEventArgs e) => await RefreshAsync();

    private void ShowAll_Changed(object sender, RoutedEventArgs e)
    {
        if (_last is not null) RenderTable(_last);
    }

    // Turning reminders back on starts the grace period over instead of popping up at once.
    private void Remind_Changed(object sender, RoutedEventArgs e) => _reminder.Reset();

    // ---------------- dark title bar ----------------

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int value, int size);

    public void ApplyTitleBarTheme(bool dark)
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd == IntPtr.Zero) return;
        int on = dark ? 1 : 0;
        DwmSetWindowAttribute(hwnd, 20, ref on, sizeof(int)); // DWMWA_USE_IMMERSIVE_DARK_MODE, this window only
        if (_last is not null) Render(_last, Advice.Evaluate(_last));
    }
}
