using System.IO;
using System.Windows;
using System.Windows.Threading;
using PCRemote.Windows.Services;

namespace PCRemote.Windows;

public partial class MainWindow
{
    private readonly DashboardTelemetry _telemetry = new();
    private DispatcherTimer _metricsTimer = null!;
    private Func<SystemMetrics> _readMetrics = null!;
    private Task? _pollTask;
    private DesktopWidget? _widget;
    private bool _shuttingDown;

    private void InitMonitoring(Func<SystemMetrics> readMetrics)
    {
        _readMetrics = readMetrics;
        HomePanel.DataContext = _telemetry;
        _metricsTimer = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromSeconds(2) };
        _metricsTimer.Tick += (_, _) => StartPoll();
        IsVisibleChanged += (_, _) => SyncMonitoring();
        StateChanged += (_, _) => SyncMonitoring();
    }

    private bool MainDashboardVisible => IsVisible && WindowState != WindowState.Minimized && HomePanel.Visibility == Visibility.Visible;
    private bool NeedsMetrics => !_shuttingDown && (MainDashboardVisible || _widget?.IsVisible == true);

    private void SyncMonitoring()
    {
        if (!NeedsMetrics) _metricsTimer.Stop();
        else if (!_metricsTimer.IsEnabled)
        {
            _metricsTimer.Start();
            StartPoll();
        }
    }

    private void StartPoll()
    {
        if (!NeedsMetrics || _pollTask?.IsCompleted == false) return;
        _pollTask = PollAsync();
    }

    private async Task PollAsync()
    {
        SystemMetrics? metrics;
        try { metrics = await Task.Run(_readMetrics); }
        catch (Exception) { metrics = null; } // A failed hardware read must not stop the interface.
        await Dispatcher.InvokeAsync(() =>
        {
            if (!NeedsMetrics) return;
            _telemetry.Present(metrics);
            if (MainDashboardVisible) RefreshHomeDevices();
        });
    }

    private void QuickPair(object sender, RoutedEventArgs e)
    {
        ShowDevices(sender, e);
        if (PairingCard.Visibility != Visibility.Visible) CreatePairing(sender, e);
    }

    internal void RestoreWidget()
    {
        if (_settings.ShowDesktopWidget) ShowDesktopWidget();
    }

    private async void OpenDesktopWidget(object sender, RoutedEventArgs e)
    {
        if (_widget is not null) { _widget.Activate(); return; }
        ShowDesktopWidget();
        await SaveWidgetAsync(true);
    }

    private void ShowDesktopWidget()
    {
        var widget = new DesktopWidget(_telemetry, _settings.DesktopWidgetTopmost,
            _settings.DesktopWidgetLeft, _settings.DesktopWidgetTop);
        _widget = widget;
        ThemeService.ApplyAccent(widget, ThemeService.FindAccent(_settings.AccentId));
        widget.PlacementChanged += async (_, _) => await SaveWidgetAsync(true);
        widget.Closed += async (_, _) =>
        {
            if (_widget != widget) return;
            var save = _shuttingDown ? Task.CompletedTask : SaveWidgetAsync(false);
            _widget = null;
            SyncMonitoring();
            await save;
        };
        widget.Show();
        SyncMonitoring();
    }

    private async Task SaveWidgetAsync(bool opened)
    {
        if (_widget is not { } widget) return;
        lock (_settings)
        {
            _settings.ShowDesktopWidget = opened;
            _settings.DesktopWidgetTopmost = widget.Topmost;
            _settings.DesktopWidgetLeft = double.IsFinite(widget.Left) ? widget.Left : null;
            _settings.DesktopWidgetTop = double.IsFinite(widget.Top) ? widget.Top : null;
        }
        var message = "";
        try { await _store.SaveAsync(_settings); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidOperationException or System.Security.Cryptography.CryptographicException)
        {
            message = "Не удалось сохранить положение виджета.";
        }
        await Dispatcher.InvokeAsync(() => WidgetHint.Text = message);
    }

    internal async Task StopMonitoringAsync()
    {
        _shuttingDown = true;
        SyncMonitoring();
        if (_pollTask is not null) await _pollTask;
        if (_widget is not null)
        {
            await SaveWidgetAsync(true);
            _widget.Close();
        }
    }
}
