using System.ComponentModel;
using PCRemote.Windows.Services;

namespace PCRemote.Windows;

public sealed record GraphReading(double X, double? Load);
public sealed record MetricTile(string Title, string Name, string Value, string Temperature, IReadOnlyList<GraphReading> Trend);

internal sealed class DashboardTelemetry : INotifyPropertyChanged
{
    private static readonly TimeSpan Span = TimeSpan.FromSeconds(60);
    private readonly Queue<SystemMetrics> _history = new();

    public event PropertyChangedEventHandler? PropertyChanged;
    public string UpdateLabel { get; private set; } = "Собираем показатели…";
    public string MemoryValue { get; private set; } = "—";
    public string MemoryDetail { get; private set; } = "Нет данных";
    public double MemoryUsage { get; private set; }
    public string Uptime { get; private set; } = "—";
    public IReadOnlyList<MetricTile> Tiles { get; private set; } = EmptyTiles();

    public void Present(SystemMetrics? snapshot)
    {
        if (snapshot is null)
        {
            _history.Clear();
            Tiles = EmptyTiles();
            UpdateLabel = "Показатели недоступны";
            MemoryValue = Uptime = "—";
            MemoryDetail = "Нет данных";
            MemoryUsage = 0;
        }
        else
        {
            var time = snapshot.SampledAt;
            if (_history.TryPeek(out var oldest) && time < oldest.SampledAt) _history.Clear();
            if (_history.Count == 0 || _history.Last().SampledAt < time) _history.Enqueue(snapshot);
            while (_history.TryPeek(out oldest) && (time - oldest.SampledAt > Span || _history.Count > 64)) _history.Dequeue();

            var tiles = new List<MetricTile> { MakeTile("Процессор", snapshot.Cpu, time, s => s.Cpu) };
            for (var i = 0; i < snapshot.Gpus.Length; i++)
            {
                var gpu = snapshot.Gpus[i];
                tiles.Add(MakeTile(snapshot.Gpus.Length > 1 ? $"Видеокарта {i + 1}" : "Видеокарта", gpu, time,
                    s => s.Gpus.FirstOrDefault(g => g.Id == gpu.Id)));
            }
            if (snapshot.Gpus.Length == 0) tiles.Add(Missing("Видеокарта"));
            Tiles = tiles;

            MemoryUsage = snapshot.Memory?.Usage is double ramLoad && double.IsFinite(ramLoad) ? Math.Clamp(ramLoad, 0, 100) : 0;
            MemoryValue = snapshot.Memory is { } ram ? $"{Gb(ram.Used)} / {Gb(ram.Total)} ГБ" : "—";
            MemoryDetail = snapshot.Memory is null ? "Нет данных" : $"{MemoryUsage:0} % занято";
            var uptime = TimeSpan.FromSeconds(Math.Max(0, snapshot.UptimeSeconds));
            Uptime = uptime.Days > 0 ? $"{uptime.Days} дн. {uptime.Hours} ч. {uptime.Minutes} мин." : $"{uptime.Hours} ч. {uptime.Minutes} мин.";
            UpdateLabel = $"Обновлено в {time.ToLocalTime():HH:mm:ss}";
        }
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(null));
    }

    private MetricTile MakeTile(string title, DeviceMetrics device, DateTimeOffset now, Func<SystemMetrics, DeviceMetrics?> select)
    {
        var trend = new List<GraphReading>();
        DateTimeOffset? previous = null;
        foreach (var sample in _history)
        {
            var x = 1 - (now - sample.SampledAt).TotalSeconds / Span.TotalSeconds;
            if (previous is { } last && sample.SampledAt - last > TimeSpan.FromSeconds(6)) trend.Add(new(x, null));
            trend.Add(new(x, select(sample)?.Load));
            previous = sample.SampledAt;
        }
        return new(title, device.Name, device.Load is double load ? $"{load:0} %" : "—",
            device.Temperature is double temp ? $"{temp:0} °C" : "Температура недоступна", trend);
    }

    private static string Gb(ulong bytes) => (bytes / (1024d * 1024 * 1024)).ToString("0.#");
    private static MetricTile Missing(string title) => new(title, "Нет данных", "—", "Температура недоступна", []);
    private static IReadOnlyList<MetricTile> EmptyTiles() => [Missing("Процессор"), Missing("Видеокарта")];
}
