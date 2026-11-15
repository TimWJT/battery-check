using System;
using System.IO;
using System.Threading;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Xunit;

namespace BatteryCheck.Tests;

/// <summary>
/// Renders the real window to PNG for README screenshots. Only runs when SCREENSHOT_DIR is set:
///   $env:SCREENSHOT_DIR="docs"; dotnet test --filter Screenshot
/// </summary>
public class ScreenshotTests
{
    [Fact]
    public void Screenshot()
    {
        string? dir = Environment.GetEnvironmentVariable("SCREENSHOT_DIR");
        if (string.IsNullOrEmpty(dir)) return;
        Directory.CreateDirectory(dir);

        Exception? error = null;
        var t = new Thread(() =>
        {
            try
            {
                var app = new App();
                app.InitializeComponent();
                var w = new MainWindow(startHidden: false) { Left = -4000, Top = 0, ShowInTaskbar = false, Height = 2600 };
                w.Show();
                var frame = new DispatcherFrame();
                var timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
                timer.Tick += (_, _) =>
                {
                    timer.Stop();
                    var content = (FrameworkElement)w.Content;
                    var dpi = VisualTreeHelper.GetDpi(w);
                    var bmp = new RenderTargetBitmap((int)(content.ActualWidth * dpi.DpiScaleX), (int)(content.ActualHeight * dpi.DpiScaleY),
                        96 * dpi.DpiScaleX, 96 * dpi.DpiScaleY, PixelFormats.Pbgra32);
                    var bg = new DrawingVisual();
                    using (var dc = bg.RenderOpen())
                        dc.DrawRectangle((Brush)app.Resources["Bg"], null, new Rect(0, 0, content.ActualWidth, content.ActualHeight));
                    bmp.Render(bg);
                    bmp.Render(content);
                    var enc = new PngBitmapEncoder();
                    enc.Frames.Add(BitmapFrame.Create(bmp));
                    using (var fs = File.Create(Path.Combine(dir, "screenshot.png"))) enc.Save(fs);
                    frame.Continue = false;
                };
                timer.Start();
                Dispatcher.PushFrame(frame);
                w.Quit(); // removes the tray icon
                Dispatcher.CurrentDispatcher.InvokeShutdown();
            }
            catch (Exception ex) { error = ex; }
        });
        t.SetApartmentState(ApartmentState.STA);
        t.Start();
        t.Join();
        if (error is not null) throw error;
    }
}
