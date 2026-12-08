using System;
using System.Linq;
using System.Threading;
using System.Windows;
using System.Windows.Media;
using Microsoft.Win32;

namespace BatteryCheck;

public partial class App : Application
{
    private const string InstanceName = "BatteryCheck.TimWJT.SingleInstance";
    private Mutex? _mutex;
    private EventWaitHandle? _showSignal;
    private UserPreferenceChangedEventHandler? _themeHandler;

    protected override void OnStartup(StartupEventArgs e)
    {
        bool startHidden = e.Args.Any(a => a.Equals("--tray", StringComparison.OrdinalIgnoreCase));

        // Only one copy runs. A second launch just brings the first window forward
        // (unless it was a --tray start, such as a second startup shortcut: then it stays quiet).
        _mutex = new Mutex(true, InstanceName, out bool first);
        _showSignal = new EventWaitHandle(false, EventResetMode.AutoReset, InstanceName + ".Show");
        if (!first)
        {
            if (!startHidden) _showSignal.Set();
            Shutdown();
            return;
        }

        base.OnStartup(e);
        ApplyTheme();
        _themeHandler = (_, args) =>
        {
            if (args.Category == UserPreferenceCategory.General) Dispatcher.BeginInvoke(ApplyTheme);
        };
        SystemEvents.UserPreferenceChanged += _themeHandler;
        // Sign-out or shutdown: remove the tray icon and exit instead of hiding to the tray.
        SessionEnding += (_, _) => (MainWindow as MainWindow)?.Quit();

        var window = new MainWindow(startHidden);
        MainWindow = window;
        if (!startHidden) window.Show();

        var listener = new Thread(() =>
        {
            try
            {
                while (_showSignal.WaitOne())
                    Dispatcher.BeginInvoke(window.ShowFromTray);
            }
            catch (ObjectDisposedException) { } // exiting
        }) { IsBackground = true, Name = "show-signal" };
        listener.Start();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        if (_themeHandler is not null) SystemEvents.UserPreferenceChanged -= _themeHandler;
        _showSignal?.Dispose();
        _mutex?.Dispose();
        base.OnExit(e);
    }

    /// <summary>Follows Windows' light/dark app setting (read only).</summary>
    private void ApplyTheme()
    {
        bool dark = false;
        using (var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", writable: false))
        {
            if (key?.GetValue("AppsUseLightTheme") is int light) dark = light == 0;
        }

        void Set(string name, string light, string darkHex) =>
            Resources[name] = new SolidColorBrush((Color)ColorConverter.ConvertFromString(dark ? darkHex : light));

        Set("Bg", "#F4F5F7", "#15171B");
        Set("Card", "#FFFFFF", "#1E2127");
        Set("CardAlt", "#F8F9FB", "#23262D");
        Set("Border", "#E2E5EA", "#30343C");
        Set("Text", "#1A1D23", "#E9EBEE");
        Set("Sub", "#5D6673", "#A1A8B3");
        Set("Accent", "#2563EB", "#4F8CFF");
        Set("AccentText", "#FFFFFF", "#0B1220");
        Set("GoodBg", "#E7F6EC", "#14301E");
        Set("GoodFg", "#166534", "#6EE7A0");
        Set("InfoBg", "#E8F0FE", "#172447");
        Set("InfoFg", "#1E40AF", "#9DBBFF");
        Set("WarnBg", "#FEF3C7", "#3A2A08");
        Set("WarnFg", "#92400E", "#FCD34D");
        Set("ChangeBg", "#EDE9FE", "#2B2350");
        Set("ChangeFg", "#5B21B6", "#C4B5FD");
        Set("NowBg", "#DBEAFE", "#1B2B4D");

        foreach (Window w in Windows)
            if (w is MainWindow mw) mw.ApplyTitleBarTheme(dark);
        IsDark = dark;
    }

    public static bool IsDark { get; private set; }
}
