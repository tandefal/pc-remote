package dev.pcremote.app

import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import dev.pcremote.app.data.ProgramUsage
import java.util.Locale

/** По чему сортировать. [full] — значение, при котором полоса заполнена, если больше никто не занял. */
private enum class Usage(val label: String, val short: String, val full: Double, val of: (ProgramUsage) -> Double) {
    CPU("Процессор", "ЦП", 10.0, { it.cpu }),
    MEMORY("Память", "ОЗУ", 1.0, { it.memory }),
    GPU("Видеокарта", "ГП", 10.0, { it.gpu }),
    IO("Чтение и запись", "Диск", 1048576.0, { it.io });

    fun text(value: Double): String {
        val (number, unit) = when (this) {
            CPU, GPU -> value to "%"
            MEMORY -> if (value >= 1073741824) value / 1073741824 to "ГБ" else value / 1048576 to "МБ"
            IO -> value / 1048576 to "МБ/с"
        }
        val digits = if (unit == "МБ" || number >= 100 || number < .05) 0 else 1
        return String.format(Locale.forLanguageTag("ru"), "%.${digits}f %s", number, unit)
    }
}

/** Кто сколько занимает на компьютере: как Диспетчер задач, но процессы одной программы сложены вместе. */
@Composable internal fun ProcessList(state: UiState, vm: MainViewModel) {
    val programs by vm.programs.collectAsStateWithLifecycle()
    var sort by rememberSaveable { mutableStateOf(Usage.CPU) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(state.credentials?.id) { lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { vm.watchProcesses() } }
    val list = rememberLazyListState()
    LaunchedEffect(sort) { list.scrollToItem(0) }
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Usage.entries.forEach { usage -> FilterChip(selected = sort == usage, onClick = { sort = usage }, label = { Text(usage.label) }) }
    }
    val known = programs
    if (known == null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        return
    }
    // По показанному значению, а не по точному: иначе строки с нулями менялись бы местами каждые две секунды
    val shown = remember(known, sort) { known.sortedWith(compareByDescending<ProgramUsage> { (sort.of(it) / sort.full * 100).toLong() }.thenByDescending { it.memory }) }
    val top = maxOf(shown.firstOrNull()?.let(sort.of) ?: 0.0, sort.full)
    LazyColumn(Modifier.fillMaxSize(), list, contentPadding = PaddingValues(bottom = 20.dp)) {
        items(shown, key = { "${it.name}/${it.file}" }) { program -> ProgramRow(program, sort, top, Modifier.animateItem(fadeInSpec = null, fadeOutSpec = null).background(MaterialTheme.colorScheme.background)) }
    }
}

@Composable private fun ProgramRow(program: ProgramUsage, sort: Usage, top: Double, modifier: Modifier) {
    val scheme = MaterialTheme.colorScheme
    val value = sort.of(program)
    Column(modifier.fillMaxWidth().semantics(mergeDescendants = true) {}) {
        Column(Modifier.padding(vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(program.name, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(sort.text(value), style = MaterialTheme.typography.titleMedium, color = scheme.primary)
            }
            Box(Modifier.fillMaxWidth().height(4.dp).clip(MaterialTheme.shapes.extraSmall).background(scheme.surfaceVariant)) {
                Box(Modifier.fillMaxWidth((value / top).toFloat().coerceIn(0f, 1f)).fillMaxHeight().background(scheme.primary))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(if (program.count > 1) "${program.file} × ${program.count}" else program.file, Modifier.weight(1f),
                    style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(Usage.entries.filter { it != sort }.joinToString(" · ") { "${it.short} ${it.text(it.of(program))}" },
                    style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1)
            }
        }
        HorizontalDivider(color = scheme.outlineVariant)
    }
}
