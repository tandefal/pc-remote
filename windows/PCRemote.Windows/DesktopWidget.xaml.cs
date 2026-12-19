using System.Windows;
using System.Windows.Input;

namespace PCRemote.Windows;

internal partial class DesktopWidget : Window
{
    public event EventHandler? PlacementChanged;

    public DesktopWidget(DashboardTelemetry telemetry, bool pinned, double? left, double? top)
    {
        InitializeComponent();
        DataContext = telemetry;
        Topmost = pinned;
        UpdatePinLabel();
        var work = SystemParameters.WorkArea;
        // Keep the drag handle on-screen after a monitor is unplugged.
        var desktop = new Rect(SystemParameters.VirtualScreenLeft, SystemParameters.VirtualScreenTop,
            SystemParameters.VirtualScreenWidth, SystemParameters.VirtualScreenHeight);
        if (left is double x && top is double y && double.IsFinite(x) && double.IsFinite(y)
            && desktop.Contains(new Rect(x, y, Width, 50)))
        {
            Left = x; Top = y;
        }
        else
        {
            Left = Math.Max(work.Left, work.Right - Width - 20);
            Top = Math.Max(work.Top, work.Bottom - 300);
        }
    }

    private void DragWidget(object sender, MouseButtonEventArgs e)
    {
        if (e.ButtonState != MouseButtonState.Pressed) return;
        DragMove();
        PlacementChanged?.Invoke(this, EventArgs.Empty);
    }

    private void TogglePin(object sender, RoutedEventArgs e)
    {
        Topmost = !Topmost;
        UpdatePinLabel();
        PlacementChanged?.Invoke(this, EventArgs.Empty);
    }

    private void UpdatePinLabel() => PinButton.Content = Topmost ? "Открепить" : "Поверх окон";
    private void CloseWidget(object sender, RoutedEventArgs e) => Close();
}
