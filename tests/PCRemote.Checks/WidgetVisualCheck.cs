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
                visual.Measure(new System.Windows.Size(widget.Width, double.PositiveInfinity));
                var height = (int)Math.Ceiling(visual.DesiredSize.Height);
                var width = (int)widget.Width;
                visual.Arrange(new Rect(0, 0, width, height));
                visual.UpdateLayout();

                var bitmap = new RenderTargetBitmap(width, height, 96, 96, PixelFormats.Pbgra32);
                bitmap.Render(visual);
                byte AlphaAt(int x, int y)
                {
                    var pixel = new byte[4];
                    bitmap.CopyPixels(new Int32Rect(x, y, 1, 1), pixel, 4, 0);
                    return pixel[3];
                }

                var background = AlphaAt(10, 40);
                var card = AlphaAt(220, 70);
                var button = AlphaAt(318, 24);
                Console.WriteLine($"Widget alpha (0-255): background={background}, card={card}, button={button}");
                if (!widget.AllowsTransparency || widget.Background is not SolidColorBrush { Color.A: 0 }
                    || background > 2 || card is < 30 or > 100 || button < 245)
                    throw new InvalidOperationException("Widget must have a clear background, translucent cards and opaque controls.");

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
