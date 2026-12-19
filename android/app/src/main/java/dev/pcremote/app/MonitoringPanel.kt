package dev.pcremote.app

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.AccessTime
import androidx.compose.material.icons.outlined.DeveloperBoard
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.pcremote.app.data.*
import java.util.Locale

@Composable
fun MonitoringPanel(state: UiState) {
    val metrics = state.monitoring
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        DeviceCard("Процессор", false, metrics?.cpu, state.history) { it.cpu }
        if (metrics?.gpus.isNullOrEmpty()) DeviceCard("Видеокарта", true, null, emptyList()) { null }
        metrics?.gpus?.forEach { gpu ->
            key(gpu.id) { DeviceCard("Видеокарта", true, gpu, state.history) { sample -> sample.gpus.firstOrNull { it.id == gpu.id } } }
        }
        MonitorCard {
            val ram = metrics?.memory
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(Icons.Outlined.Memory, null, Modifier.size(19.dp), tint = MaterialTheme.colorScheme.primary)
                Text("Память", style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
                if (ram != null) Text(value(ram.usage, "%"), color = MaterialTheme.colorScheme.primary)
            }
            Text(if (ram == null) "Нет данных" else "${gb(ram.used)} / ${gb(ram.total)} ГБ",
                style = MaterialTheme.typography.headlineSmall)
            if (ram != null) {
                LinearProgressIndicator(progress = { (ram.usage / 100).toFloat().coerceIn(0f, 1f) },
                    modifier = Modifier.fillMaxWidth().height(5.dp))
                Text("Доступно ${gb(ram.available)} ГБ", style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        MonitorCard {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(Icons.Outlined.AccessTime, null, Modifier.size(19.dp), tint = MaterialTheme.colorScheme.primary)
                Text("Время работы", modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                Text(metrics?.uptimeSeconds?.let {
                    val days = it / 86400
                    (if (days > 0) "${days} дн. " else "") + "${it / 3600 % 24} ч ${it / 60 % 60} мин"
                } ?: "Нет данных", style = MaterialTheme.typography.labelLarge)
            }
        }
    }
}

@Composable
private fun MonitorCard(content: @Composable ColumnScope.() -> Unit) {
    RemoteCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 9.dp), verticalArrangement = Arrangement.spacedBy(3.dp), content = content)
    }
}

@Composable
private fun DeviceCard(title: String, gpu: Boolean, device: DeviceMetrics?, history: List<MonitoringPoint>, select: (SystemMetrics) -> DeviceMetrics?) {
    MonitorCard {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(if (gpu) Icons.Outlined.DeveloperBoard else Icons.Outlined.Memory, null, Modifier.size(19.dp),
                tint = MaterialTheme.colorScheme.primary)
            Text(title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
            Text("60 с", color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.labelSmall)
        }
        device?.name?.takeIf { it.isNotBlank() }?.let {
            Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodySmall,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        MetricLine("Загрузка", device?.load, "%", history, 100.0) { select(it)?.load }
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        MetricLine("Температура", device?.temperature, "°C", history, 150.0) { select(it)?.temperature }
    }
}

@Composable
private fun MetricLine(label: String, number: Double?, unit: String, history: List<MonitoringPoint>, maximum: Double, select: (SystemMetrics) -> Double?) {
    val accent = MaterialTheme.colorScheme.primary
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        if (maxWidth < 238.dp || LocalDensity.current.fontScale > 1.3f) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                MetricReading(label, number, unit)
                HistoryChart(history, maximum, accent, Modifier.fillMaxWidth().height(36.dp), select)
            }
        } else {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                Box(Modifier.weight(.85f)) { MetricReading(label, number, unit) }
                HistoryChart(history, maximum, accent, Modifier.weight(1.15f).height(36.dp), select)
            }
        }
    }
}

@Composable
private fun MetricReading(label: String, number: Double?, unit: String) {
    Column {
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value(number, unit), style = if (number == null) MaterialTheme.typography.bodyMedium
              else if (unit == "%") MaterialTheme.typography.headlineSmall else MaterialTheme.typography.titleLarge)
    }
}

@Composable
private fun HistoryChart(history: List<MonitoringPoint>, maximum: Double, accent: Color, modifier: Modifier, select: (SystemMetrics) -> Double?) {
    val grid = MaterialTheme.colorScheme.outlineVariant
    val end = history.lastOrNull()?.time ?: 0L
    Canvas(modifier) {
        val top = 3.dp.toPx()
        val bottom = size.height - top
        drawLine(grid, Offset(0f, bottom), Offset(size.width, bottom))
        drawLine(grid.copy(alpha = .55f), Offset(0f, (top + bottom) / 2f), Offset(size.width, (top + bottom) / 2f))

        val segments = mutableListOf<MutableList<Offset>>()
        var current: MutableList<Offset>? = null
        var previous = 0L
        history.forEach { point ->
            val number = select(point.metrics)
            if (number == null) current = null
            else {
                val x = (1f - (end - point.time).toFloat() / 60_000f).coerceIn(0f, 1f) * size.width
                val y = bottom - (bottom - top) * (number / maximum).coerceIn(0.0, 1.0).toFloat()
                if (current == null || point.time - previous > 5000) {
                    current = mutableListOf<Offset>().also { segments.add(it) }
                }
                current?.add(Offset(x, y))
            }
            previous = point.time
        }
        segments.forEach { points ->
            if (points.size == 1) drawCircle(accent, 2.dp.toPx(), points.first())
            else {
                val line = Path().apply {
                    moveTo(points.first().x, points.first().y)
                    points.drop(1).forEach { lineTo(it.x, it.y) }
                }
                val area = Path().apply {
                    addPath(line)
                    lineTo(points.last().x, bottom)
                    lineTo(points.first().x, bottom)
                    close()
                }
                drawPath(area, Brush.verticalGradient(listOf(accent.copy(alpha = .23f), Color.Transparent), top, bottom))
                drawPath(line, accent, style = Stroke(1.7.dp.toPx()))
            }
        }
    }
}

private fun value(number: Double?, unit: String) = number?.let { String.format(Locale.forLanguageTag("ru"), "%.0f %s", it, unit) } ?: "Нет данных"
private fun gb(bytes: Double) = String.format(Locale.forLanguageTag("ru"), "%.1f", bytes / 1073741824.0)
