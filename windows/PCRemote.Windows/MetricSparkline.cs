using System.Windows;
using System.Windows.Media;
using Brush = System.Windows.Media.Brush;
using Color = System.Windows.Media.Color;
using Pen = System.Windows.Media.Pen;
using Point = System.Windows.Point;

namespace PCRemote.Windows;

public sealed class MetricSparkline : FrameworkElement
{
    public static readonly DependencyProperty ReadingsProperty = DependencyProperty.Register(nameof(Readings), typeof(IReadOnlyList<GraphReading>),
        typeof(MetricSparkline), new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));
    public static readonly DependencyProperty LineBrushProperty = DependencyProperty.Register(nameof(LineBrush), typeof(Brush),
        typeof(MetricSparkline), new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));

    public IReadOnlyList<GraphReading>? Readings { get => (IReadOnlyList<GraphReading>?)GetValue(ReadingsProperty); set => SetValue(ReadingsProperty, value); }
    public Brush? LineBrush { get => (Brush?)GetValue(LineBrushProperty); set => SetValue(LineBrushProperty, value); }

    protected override void OnRender(DrawingContext dc)
    {
        var width = ActualWidth - 4;
        var height = ActualHeight - 4;
        if (width <= 0 || height <= 0 || LineBrush is null) return;

        var guide = new Pen(new SolidColorBrush(Color.FromArgb(52, 166, 194, 212)), 1);
        for (var i = 0; i <= 2; i++)
        {
            var y = 2 + i * height / 2;
            dc.DrawLine(guide, new Point(2, y), new Point(width + 2, y));
        }
        if (Readings is null) return;
        var fill = LineBrush.Clone();
        fill.Opacity = .12;
        var stroke = new Pen(LineBrush, 2) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
        var segment = new List<Point>();
        foreach (var point in Readings)
        {
            if (point.Load is not double load || !double.IsFinite(load))
            {
                DrawSegment();
                continue;
            }
            segment.Add(new Point(2 + Math.Clamp(point.X, 0, 1) * width, 2 + (1 - Math.Clamp(load, 0, 100) / 100) * height));
        }
        DrawSegment();

        void DrawSegment()
        {
            if (segment.Count == 0) return;
            if (segment.Count == 1) dc.DrawEllipse(LineBrush, null, segment[0], 2.5, 2.5);
            else
            {
                var baseline = height + 2;
                var area = new StreamGeometry();
                using (var ctx = area.Open())
                {
                    ctx.BeginFigure(new Point(segment[0].X, baseline), true, true);
                    ctx.PolyLineTo(segment, false, false);
                    ctx.LineTo(new Point(segment[^1].X, baseline), false, false);
                }
                dc.DrawGeometry(fill, null, area);
                var line = new StreamGeometry();
                using (var ctx = line.Open())
                {
                    ctx.BeginFigure(segment[0], false, false);
                    ctx.PolyLineTo(segment.Skip(1).ToList(), true, false);
                }
                dc.DrawGeometry(null, stroke, line);
            }
            segment.Clear();
        }
    }
}
