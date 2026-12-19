using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;

namespace PCRemote.Windows.Services;

public static class ThemeService
{
    internal sealed record Accent(string Id, string Label, Color Color)
    {
        public Brush Swatch => new SolidColorBrush(Color);
    }

    internal static IReadOnlyList<Accent> Accents { get; } =
    [
        new("mint", "Мята", Color.FromRgb(0x96, 0xF5, 0xCB)),
        new("sky", "Небо", Color.FromRgb(0x91, 0xD4, 0xFF)),
        new("lavender", "Лаванда", Color.FromRgb(0xCA, 0xB6, 0xFF)),
        new("rose", "Роза", Color.FromRgb(0xFF, 0xB8, 0xD3)),
        new("amber", "Янтарь", Color.FromRgb(0xFF, 0xD1, 0x8B)),
        new("silver", "Серебро", Color.FromRgb(0xCF, 0xD9, 0xE5))
    ];

    internal static Accent FindAccent(string? id) => Accents.FirstOrDefault(accent => accent.Id == id) ?? Accents[0];

    internal static void ApplyAccent(Window window, Accent accent)
    {
        var baseColor = Color.FromRgb(0x13, 0x22, 0x2C);
        Color Blend(double ratio) => Color.FromRgb(
            (byte)(baseColor.R + (accent.Color.R - baseColor.R) * ratio),
            (byte)(baseColor.G + (accent.Color.G - baseColor.G) * ratio),
            (byte)(baseColor.B + (accent.Color.B - baseColor.B) * ratio));
        window.Resources["AccentBrush"] = accent.Swatch;
        window.Resources["NavSelectionBrush"] = new SolidColorBrush(Blend(.22));
        window.Resources["NavBrush"] = new LinearGradientBrush(Blend(.19), Blend(.025), 74);
    }

    // Keep native caption buttons, resizing and DPI behavior; request a dark caption on supported Windows.
    public static void ApplyWindow(Window window)
    {
        var enabled = 1;
        _ = DwmSetWindowAttribute(new WindowInteropHelper(window).Handle, 20, ref enabled, sizeof(int));
    }

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);
}
