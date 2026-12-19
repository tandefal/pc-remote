using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.IO;

internal static class WidgetVisualCheck
{
    internal static void Run(string? output)
    {
        Exception? error = null;
        var thread = new Thread(() =>
        {
            try
            {
                var app = new System.Windows.Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
                app.Resources.MergedDictionaries.Add(new ResourceDictionary
                {
                    Source = new Uri("/PCRemote;component/Styles/Controls.xaml", UriKind.Relative)
                });
                var assembly = typeof(PCRemote.Windows.Models.AppSettings).Assembly;
                var telemetry = Activator.CreateInstance(assembly.GetType("PCRemote.Windows.DashboardTelemetry", true)!, nonPublic: true);
                var widget = (Window)Activator.CreateInstance(assembly.GetType("PCRemote.Windows.DesktopWidget", true)!,
                    [telemetry, false, null, null])!;
                var visual = (FrameworkElement)widget.Content;
                widget.Left = -10000;
                widget.Top = -10000;
                widget.Show();
                widget.UpdateLayout();
                var height = (int)Math.Ceiling(visual.ActualHeight);
                var width = (int)Math.Ceiling(visual.ActualWidth);

                var bitmap = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);
                bitmap.Render(visual);
                byte AlphaAt(int x, int y)
                {
                    var pixel = new byte[4];
                    bitmap.CopyPixels(new Int32Rect(x, y, 1, 1), pixel, 4, 0);
                    return pixel[3];
                }

                var corner = AlphaAt(0, 0);
                var border = AlphaAt(1, 40);
                var background = AlphaAt(10, 40);
                var card = AlphaAt(220, 70);
                var button = AlphaAt(318, 24);
                Console.WriteLine($"Widget alpha (0-255): corner={corner}, border={border}, background={background}, card={card}, button={button}");
                if (!widget.AllowsTransparency || widget.Background is not SolidColorBrush { Color.A: 0 }
                    || corner > 2 || border < 200 || background is < 110 or > 145 || card < background + 15 || card > 195 || button < 245)
                    throw new InvalidOperationException("Widget must have clear corners, a visible border, a translucent panel with distinct cards, and opaque controls.");

                if (output is not null)
                {
                    var encoder = new PngBitmapEncoder();
                    encoder.Frames.Add(BitmapFrame.Create(bitmap));
                    using var stream = File.Create(output);
                    encoder.Save(stream);
                }
                widget.Close();
                app.Shutdown();
            }
            catch (Exception ex) { error = ex; }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        if (error is not null) throw new InvalidOperationException("Widget visual check failed.", error);
    }
}
