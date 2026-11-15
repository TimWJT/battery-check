using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using Forms = System.Windows.Forms;

namespace BatteryCheck;

/// <summary>The little battery in the notification area. Green = fine, amber = something to look at.</summary>
internal sealed class TrayIcon : IDisposable
{
    private readonly Forms.NotifyIcon _icon;
    private Icon? _current;
    private string _key = "";
    private string _tooltip = "";
    private bool _disposed;

    public event Action? OpenRequested;
    public event Action? QuitRequested;

    public TrayIcon()
    {
        var menu = new Forms.ContextMenuStrip();
        menu.Items.Add("Open Battery Check", null, (_, _) => OpenRequested?.Invoke());
        menu.Items.Add(new Forms.ToolStripSeparator());
        menu.Items.Add("Quit Battery Check", null, (_, _) => QuitRequested?.Invoke());

        _icon = new Forms.NotifyIcon
        {
            Text = "Battery Check",
            ContextMenuStrip = menu,
            Visible = true,
        };
        _icon.MouseClick += (_, e) => { if (e.Button == Forms.MouseButtons.Left) OpenRequested?.Invoke(); };
        _icon.BalloonTipClicked += (_, _) => OpenRequested?.Invoke();
        SetState(warning: false, percent: null, tooltip: "Battery Check");
    }

    public void SetState(bool warning, int? percent, string tooltip)
    {
        if (_disposed) return;
        string text = tooltip.Length > 63 ? tooltip[..63] : tooltip;
        if (text != _tooltip)
        {
            _tooltip = text;
            _icon.Text = text;
        }
        string key = $"{warning}|{percent / 10}";
        if (key == _key) return;
        _key = key;

        var old = _current;
        _current = Draw(32, warning ? Color.FromArgb(245, 158, 11) : Color.FromArgb(34, 197, 94), percent ?? 100);
        _icon.Icon = _current;
        old?.Dispose();
    }

    public void Notify(string title, string text)
    {
        if (_disposed) return;
        _icon.BalloonTipTitle = title;
        _icon.BalloonTipText = text;
        _icon.BalloonTipIcon = Forms.ToolTipIcon.Warning;
        _icon.ShowBalloonTip(10_000);
    }

    public void NotifyInfo(string title, string text)
    {
        if (_disposed) return;
        _icon.BalloonTipTitle = title;
        _icon.BalloonTipText = text;
        _icon.BalloonTipIcon = Forms.ToolTipIcon.Info;
        _icon.ShowBalloonTip(5_000);
    }

    /// <summary>Draws a battery outline filled to <paramref name="percent"/>.</summary>
    internal static Icon Draw(int size, Color fill, int percent)
    {
        using var bmp = new Bitmap(size, size);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.Clear(Color.Transparent);
            float s = size / 32f;
            var body = new RectangleF(2 * s, 8 * s, 25 * s, 16 * s);
            using var outline = new Pen(Color.White, 2.4f * s);
            using var shadow = new Pen(Color.FromArgb(160, 0, 0, 0), 4.4f * s);
            using var fillBrush = new SolidBrush(fill);
            using var white = new SolidBrush(Color.White);

            float inner = (body.Width - 5 * s) * Math.Clamp(percent, 8, 100) / 100f;
            g.DrawRectangle(shadow, body.X, body.Y, body.Width, body.Height);
            g.FillRectangle(fillBrush, body.X + 2.5f * s, body.Y + 2.5f * s, inner, body.Height - 5 * s);
            g.DrawRectangle(outline, body.X, body.Y, body.Width, body.Height);
            g.FillRectangle(white, body.Right + 1 * s, 12 * s, 3 * s, 8 * s);
        }
        IntPtr h = bmp.GetHicon();
        try
        {
            using var temp = Icon.FromHandle(h);
            return (Icon)temp.Clone();
        }
        finally
        {
            DestroyIcon(h);
        }
    }

    [DllImport("user32.dll")]
    private static extern bool DestroyIcon(IntPtr handle);

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _icon.Visible = false;
        var menu = _icon.ContextMenuStrip;
        _icon.Dispose();
        menu?.Dispose();
        _current?.Dispose();
    }
}
