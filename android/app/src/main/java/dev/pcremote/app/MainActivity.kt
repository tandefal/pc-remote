package dev.pcremote.app

import android.graphics.BitmapFactory
import android.os.Bundle
import android.util.Base64
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.compose.setContent
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.clickable
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.style.TextAlign
import dev.pcremote.app.data.ComputerCredentials
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.pcremote.app.data.RemoteApp

class MainActivity : ComponentActivity() {
    private val viewModel: MainViewModel by viewModels()
    private val updates: UpdateViewModel by viewModels()
    private var scanSuccess: ((String) -> Unit)? = null
    private var scanError: ((String) -> Unit)? = null
    private val qrLauncher: ActivityResultLauncher<ScanOptions> = registerForActivityResult(ScanContract()) { result ->
        val value = result.contents
        if (value == null) scanError?.invoke("Сканирование отменено.") else scanSuccess?.invoke(value)
        scanSuccess = null; scanError = null
    }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        )
        val appearance = getSharedPreferences("appearance", MODE_PRIVATE)
        setContent {
            val state by viewModel.state.collectAsStateWithLifecycle()
            var accent by remember { mutableStateOf(RemoteAccent.fromId(appearance.getString("accent", null))) }
            PCRemoteTheme(accent) {
                PCRemoteApp(state, viewModel, updates, accent, { selected ->
                    accent = selected
                    appearance.edit().putString("accent", selected.id).apply()
                }, ::scanQr)
            }
        }
    }
    override fun onStart() { super.onStart(); viewModel.startActive() }
    override fun onStop() { viewModel.stopActive(); super.onStop() }
    private fun scanQr(onResult: (String) -> Unit, onError: (String) -> Unit) {
        scanSuccess = onResult; scanError = onError
        qrLauncher.launch(ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setPrompt("Наведите камеру на QR-код PC Remote").setBeepEnabled(false).setOrientationLocked(true))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable private fun PCRemoteApp(state: UiState, vm: MainViewModel, updates: UpdateViewModel, accent: RemoteAccent, onAccent: (RemoteAccent) -> Unit, scan: ((String) -> Unit, (String) -> Unit) -> Unit) {
    if (state.page == Page.SCREEN) return ScreenPage(vm)
    var showMore by remember { mutableStateOf(false) }
    if (showMore && state.credentials != null) {
        ModalBottomSheet(onDismissRequest = { showMore = false }) {
            Column(Modifier.padding(bottom = 24.dp)) {
                Text("Ещё", Modifier.padding(horizontal = 24.dp, vertical = 12.dp), style = MaterialTheme.typography.headlineSmall)
                listOf(
                    Triple(Page.COMPUTERS, Icons.Outlined.Computer, "Компьютеры"),
                    Triple(Page.SETTINGS, Icons.Outlined.Settings, "Настройки")
                ).forEach { (page, icon, label) ->
                    ListItem(
                        headlineContent = { Text(label) },
                        leadingContent = { Icon(icon, null) },
                        trailingContent = { if (state.page == page) Icon(Icons.Outlined.Check, "Выбрано", tint = MaterialTheme.colorScheme.primary) },
                        modifier = Modifier.clickable { showMore = false; vm.select(page) },
                        colors = ListItemDefaults.colors(containerColor = androidx.compose.ui.graphics.Color.Transparent)
                    )
                }
            }
        }
    }
    val scheme = MaterialTheme.colorScheme
    val railShape = RoundedCornerShape(28.dp)
    Scaffold(containerColor = scheme.background, bottomBar = {
        NavigationBar(
            modifier = Modifier.navigationBarsPadding().padding(start = 12.dp, end = 12.dp, bottom = 8.dp)
                .clip(railShape)
                .background(Brush.linearGradient(listOf(
                    lerp(scheme.surface, scheme.primary, .16f), scheme.surfaceContainerLow,
                    lerp(scheme.surface, scheme.primary, .12f)
                )))
                .border(1.dp, Brush.linearGradient(listOf(scheme.primary.copy(alpha = .65f), scheme.outlineVariant, scheme.primary.copy(alpha = .45f))), railShape),
            containerColor = Color.Transparent, tonalElevation = 0.dp, windowInsets = WindowInsets(0, 0, 0, 0)
        ) {
            if (state.credentials != null) {
                NavItem(state.page == Page.HOME, Icons.Outlined.Home, "Главная") { vm.select(Page.HOME) }
                NavItem(state.page == Page.SYSTEM, Icons.Outlined.MonitorHeart, "Система") { vm.select(Page.SYSTEM) }
                NavItem(state.page == Page.APPS, Icons.Outlined.Apps, "Приложения") { vm.select(Page.APPS) }
                NavItem(state.page == Page.COMPUTERS || state.page == Page.SETTINGS, Icons.Outlined.MoreHoriz, "Ещё") { showMore = true }
            } else {
                NavItem(state.page == Page.CONNECT, Icons.Outlined.QrCodeScanner, "Подключение") { vm.select(Page.CONNECT) }
                NavItem(state.page == Page.SETTINGS, Icons.Outlined.Settings, "Настройки") { vm.select(Page.SETTINGS) }
            }
        }
    }) { padding ->
        Box(Modifier.fillMaxSize().padding(padding).background(MaterialTheme.colorScheme.background)) {
            when (state.page) {
                Page.CONNECT -> ConnectScreen(state, { scan(vm::acceptQr, vm::reportError) })
                Page.SCREEN -> Unit // Занимает весь экран, без нижней навигации
                Page.HOME -> if (state.connecting) ConnectingScreen(state) else HomeScreen(state, vm)
                Page.SYSTEM -> if (state.connecting) ConnectingScreen(state) else SystemScreen(state)
                Page.APPS -> if (state.connecting) ConnectingScreen(state) else AppsScreen(state, vm)
                Page.COMPUTERS -> ComputersScreen(state, vm) { scan(vm::acceptQr, vm::reportError) }
                Page.SETTINGS -> SettingsScreen(updates, accent, onAccent)
            }
            if (state.loading) LinearProgressIndicator(Modifier.fillMaxWidth().align(Alignment.TopCenter))
            state.error?.let { MessageBanner(it, true, vm::dismissError, Modifier.align(Alignment.BottomCenter)) }
                ?: state.notice?.let { MessageBanner(it, false, vm::dismissNotice, Modifier.align(Alignment.BottomCenter)) }
        }
    }
}

@Composable private fun SettingsScreen(vm: UpdateViewModel, accent: RemoteAccent, onAccent: (RemoteAccent) -> Unit) {
    val state by vm.state.collectAsStateWithLifecycle()
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(16.dp), contentPadding = PaddingValues(vertical = 24.dp)) {
        item { Text("Настройки", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold) }
        item { AccentPicker(accent, onAccent) }
        item {
            RemoteCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Outlined.SystemUpdate, null, tint = MaterialTheme.colorScheme.primary)
                        Spacer(Modifier.width(12.dp))
                        Text("Обновления приложения", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    }
                    Text("PC Remote ${BuildConfig.VERSION_NAME}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Button(onClick = vm::check, enabled = !state.busy, modifier = Modifier.fillMaxWidth()) { Text("Проверить обновления") }
                    if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                    if (state.message.isNotBlank()) Text(state.message)
                }
            }
        }
        state.release?.let { release ->
            item { Text(release.notes.ifBlank { "Новая версия PC Remote" }) }
            item { Button(onClick = if (state.apk == null) vm::download else vm::install, enabled = !state.busy) { Text(if (state.apk == null) "Скачать обновление" else "Установить") } }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun AccentPicker(accent: RemoteAccent, onAccent: (RemoteAccent) -> Unit) {
    RemoteCard(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Цвет акцента", style = MaterialTheme.typography.titleMedium)
            Text("Меняет кнопки, навигацию и графики", color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                RemoteAccent.entries.forEach { option ->
                    FilterChip(
                        selected = accent == option, onClick = { onAccent(option) },
                        label = { Text(option.label) },
                        leadingIcon = { Box(Modifier.size(16.dp).clip(RoundedCornerShape(50)).background(option.color)) }
                    )
                }
            }
        }
    }
}

@Composable private fun RowScope.NavItem(selected: Boolean, icon: ImageVector, label: String, onClick: () -> Unit) { NavigationBarItem(selected = selected, onClick = onClick, icon = { Icon(icon, null) }, label = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) }, colors = NavigationBarItemDefaults.colors(indicatorColor = MaterialTheme.colorScheme.primaryContainer, selectedIconColor = MaterialTheme.colorScheme.primary, selectedTextColor = MaterialTheme.colorScheme.onSurface, unselectedIconColor = MaterialTheme.colorScheme.onSurfaceVariant, unselectedTextColor = MaterialTheme.colorScheme.onSurfaceVariant)) }

@Composable private fun ConnectScreen(state: UiState, scan: () -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 28.dp, vertical = 40.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Surface(shape = RoundedCornerShape(28.dp), color = MaterialTheme.colorScheme.primaryContainer) { Icon(Icons.Outlined.QrCodeScanner, null, Modifier.padding(24.dp).size(56.dp), tint = MaterialTheme.colorScheme.onPrimaryContainer) }
        Spacer(Modifier.height(24.dp)); Text("PC Remote", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary); Spacer(Modifier.height(12.dp)); Text("Подключение к компьютеру", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
        Spacer(Modifier.height(12.dp)); Text("На компьютере откройте «Устройства», нажмите «Добавить телефон» и отсканируйте QR-код.", textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(28.dp)); Button(onClick = scan, enabled = !state.pairing, modifier = Modifier.fillMaxWidth().height(54.dp)) { Icon(Icons.Outlined.QrCodeScanner, null); Spacer(Modifier.width(10.dp)); Text(if (state.pairing) "Поиск компьютера…" else "Сканировать QR-код") }
        if (state.pairing) { Spacer(Modifier.height(16.dp)); CircularProgressIndicator() }
    }
}

@Composable private fun ConnectingScreen(state: UiState) {
    Column(Modifier.fillMaxSize().padding(28.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        CircularProgressIndicator()
        Spacer(Modifier.height(24.dp))
        Text("Подключение…", style = MaterialTheme.typography.headlineSmall)
        Spacer(Modifier.height(12.dp))
        Text(state.credentials?.name.orEmpty(), textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable private fun SystemScreen(state: UiState) {
    LazyColumn(
        Modifier.fillMaxSize().padding(horizontal = 20.dp),
        contentPadding = PaddingValues(top = 22.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Text("Система", style = MaterialTheme.typography.headlineMedium)
            Text(
                listOfNotNull(state.credentials?.name, if (state.online) "В сети" else "Нет соединения").joinToString(" · "),
                style = MaterialTheme.typography.labelLarge,
                color = if (state.online) RemoteSuccess else MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
        item { MonitoringPanel(state) }
    }
}

@Composable private fun HomeScreen(state: UiState, vm: MainViewModel) {
    var confirmShutdown by remember { mutableStateOf(false) }
    var confirmReboot by remember { mutableStateOf(false) }
    if (confirmShutdown) Confirm("Выключить компьютер?", "Все несохранённые данные могут быть потеряны.", { confirmShutdown = false; vm.shutdown() }, { confirmShutdown = false })
    if (confirmReboot) Confirm("Перезагрузить компьютер?", "Сохраните данные в открытых приложениях перед перезагрузкой.", { confirmReboot = false; vm.reboot() }, { confirmReboot = false })
    val ready = state.online && !state.loading
    LazyColumn(
        Modifier.fillMaxSize().padding(horizontal = 20.dp),
        contentPadding = PaddingValues(vertical = 24.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        item {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(Icons.Outlined.Computer, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(28.dp))
                Text("PC Remote", style = MaterialTheme.typography.headlineMedium, modifier = Modifier.weight(1f))
                FilledTonalIconButton(onClick = { vm.select(Page.SETTINGS) }) {
                    Icon(Icons.Outlined.Settings, "Настройки")
                }
            }
        }
        item {
            RemoteCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(18.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        val scheme = MaterialTheme.colorScheme
                        val display = MaterialTheme.shapes.medium
                        Box(
                            Modifier.size(width = 88.dp, height = 68.dp).clip(display)
                                .background(Brush.linearGradient(listOf(scheme.primaryContainer, scheme.surface)))
                                .border(1.dp, scheme.primary.copy(alpha = .24f), display),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(Icons.Outlined.Computer, null, Modifier.size(43.dp), tint = scheme.primary)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text(state.credentials?.name ?: "Компьютер", style = MaterialTheme.typography.titleLarge)
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                val statusColor = if (state.online) RemoteSuccess else scheme.onSurfaceVariant
                                Box(Modifier.size(8.dp).clip(RoundedCornerShape(50)).background(statusColor))
                                Text(if (state.online) "В сети" else "Нет соединения", color = statusColor, style = MaterialTheme.typography.labelLarge)
                            }
                        }
                    }
                    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Outlined.Lan, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(if (state.remote) "Через интернет" else "Локальная сеть", modifier = Modifier.weight(1f), style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                        val address = state.credentials?.relay?.takeIf { state.remote }?.let { java.net.URL(it.url).host } ?: state.credentials?.host
                        address?.takeIf { it.isNotBlank() }?.let {
                            Text(it, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
        item { Text("Управление", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(top = 8.dp)) }
        item {
            NavigationCard(Icons.Outlined.ScreenshotMonitor, "Экран компьютера", "Картинка, мышь и сочетания клавиш") { vm.select(Page.SCREEN) }
        }
        item {
            Button(onClick = vm::lock, enabled = ready && state.locked == false, modifier = Modifier.fillMaxWidth().heightIn(min = 60.dp), shape = MaterialTheme.shapes.large) {
                Icon(Icons.Outlined.Lock, null)
                Spacer(Modifier.width(10.dp))
                Text(if (state.locked == true) "Компьютер заблокирован" else "Заблокировать")
            }
        }
        item {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                PowerTile(Icons.Outlined.RestartAlt, "Перезагрузить", ready, Modifier.weight(1f)) { confirmReboot = true }
                PowerTile(Icons.Outlined.PowerSettingsNew, "Выключить", ready, Modifier.weight(1f)) { confirmShutdown = true }
            }
        }
        item {
            val load = state.monitoring?.cpu?.load
            val memory = state.monitoring?.memory?.usage
            val summary = listOfNotNull(load?.let { "ЦП ${it.toInt()} %" }, memory?.let { "Память ${it.toInt()} %" })
            NavigationCard(Icons.Outlined.MonitorHeart, "Состояние системы", summary.ifEmpty { listOf("ЦП, видеокарта и память") }.joinToString(" · ")) { vm.select(Page.SYSTEM) }
        }
    }
}

@Composable private fun NavigationCard(icon: ImageVector, title: String, subtitle: String, open: () -> Unit) {
    RemoteCard(Modifier.fillMaxWidth().clickable(onClick = open)) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 13.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Icon(icon, null, tint = MaterialTheme.colorScheme.primary)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, style = MaterialTheme.typography.titleMedium)
                Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Icon(Icons.Outlined.ChevronRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable private fun PowerTile(icon: ImageVector, label: String, enabled: Boolean, modifier: Modifier, action: () -> Unit) {
    OutlinedButton(onClick = action, enabled = enabled, modifier = modifier.heightIn(min = 76.dp),
        shape = MaterialTheme.shapes.large, contentPadding = PaddingValues(horizontal = 6.dp, vertical = 10.dp),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = MaterialTheme.colorScheme.surface,
            contentColor = MaterialTheme.colorScheme.onSurface
        )) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Icon(icon, null)
            Text(label, textAlign = TextAlign.Center)
        }
    }
}

@Composable private fun ComputersScreen(state: UiState, vm: MainViewModel, scan: () -> Unit) {
    var removing by remember { mutableStateOf<ComputerCredentials?>(null) }
    removing?.let { computer ->
        Confirm("Удалить сопряжение с «${computer.name}»?", "Компьютер будет удалён с телефона. Для подключения понадобится новый QR-код. Запись телефона на ПК можно удалить в разделе «Устройства».",
            { removing = null; vm.removeComputer(computer.id) }, { removing = null })
    }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        Text("Компьютеры", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp))
        Text("Выберите компьютер для управления или добавьте ещё один.", color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(bottom = 16.dp))
        Button(onClick = scan, enabled = !state.loading && !state.pairing, modifier = Modifier.fillMaxWidth()) { Icon(Icons.Outlined.QrCodeScanner, null); Spacer(Modifier.width(8.dp)); Text(if (state.pairing) "Поиск компьютера…" else "Добавить компьютер") }
        Spacer(Modifier.height(16.dp))
        LazyColumn(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            items(state.computers, key = { it.id }) { computer ->
                val selected = state.credentials?.id == computer.id
                Card(onClick = { vm.selectComputer(computer.id) }, enabled = !state.loading && !state.pairing, modifier = Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp), border = BorderStroke(1.dp, if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface, disabledContainerColor = MaterialTheme.colorScheme.primaryContainer, disabledContentColor = MaterialTheme.colorScheme.onSurface)) {
                    Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Outlined.Computer, null, Modifier.size(32.dp), tint = MaterialTheme.colorScheme.primary)
                        Spacer(Modifier.width(14.dp))
                        Column(Modifier.weight(1f)) {
                            Text(computer.name, fontWeight = FontWeight.SemiBold)
                            Text(if (selected) "Выбран · ${if (state.online) "в сети" else "проверка соединения…"}" else "Нажмите, чтобы переключиться", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        if (selected) Icon(Icons.Outlined.CheckCircle, "Выбран", tint = MaterialTheme.colorScheme.primary)
                        IconButton(onClick = { removing = computer }, enabled = !state.loading && !state.pairing) {
                            Icon(Icons.Outlined.DeleteOutline, "Удалить сопряжение", tint = MaterialTheme.colorScheme.error)
                        }
                    }
                }
            }
        }
    }
}

@Composable private fun AppsScreen(state: UiState, vm: MainViewModel) {
    var terminate by remember { mutableStateOf<RemoteApp?>(null) }
    terminate?.let { app -> Confirm("Завершить ${app.name} принудительно?", "Несохранённые данные будут потеряны.", { terminate = null; vm.terminate(app.id) }, { terminate = null }) }
    var processes by rememberSaveable { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        Text(if (processes) "Процессы" else "Приложения", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 12.dp))
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(bottom = 12.dp)) {
            listOf("Приложения", "Процессы").forEachIndexed { index, label ->
                SegmentedButton(selected = processes == (index == 1), onClick = { processes = index == 1 }, shape = SegmentedButtonDefaults.itemShape(index, 2)) { Text(label) }
            }
        }
        if (!state.online) EmptyState(Icons.Outlined.CloudOff, "Соединение не установлено", "Список появится автоматически после подключения.")
        else if (processes) ProcessList(state, vm)
        else if (state.apps.isEmpty()) EmptyState(Icons.Outlined.Apps, "Нет открытых приложений", "Откройте приложение на компьютере — список обновится автоматически.")
        else LazyColumn(
            Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            contentPadding = PaddingValues(bottom = 20.dp)
        ) {
            items(state.apps, key = { it.id }) { app ->
                AppRow(app, !state.loading) { terminate = app }
            }
        }
    }
}

@Composable private fun AppRow(app: RemoteApp, enabled: Boolean, terminate: () -> Unit) {
    RemoteCard(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            val bitmap = remember(app.iconPngBase64) { runCatching {
                val bytes = Base64.decode(app.iconPngBase64, Base64.DEFAULT)
                BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
            }.getOrNull() }
            Surface(shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.surfaceVariant) {
                Box(Modifier.padding(10.dp)) {
                    if (bitmap != null) Image(bitmap, null, Modifier.size(32.dp))
                    else Icon(Icons.Outlined.Window, null, Modifier.size(32.dp), tint = MaterialTheme.colorScheme.primary)
                }
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(app.name, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(if (app.windowCount == 0) "В трее" else "Окон: ${app.windowCount}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            IconButton(onClick = terminate, enabled = enabled) {
                Icon(Icons.Outlined.Close, "Завершить ${app.name} принудительно", tint = if (enabled) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f))
            }
        }
    }
}
@Composable private fun MessageBanner(message: String, error: Boolean, dismiss: () -> Unit, modifier: Modifier = Modifier) { val container = if (error) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer; val content = if (error) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onSecondaryContainer; Surface(modifier.padding(16.dp), color = container, shape = RoundedCornerShape(12.dp), shadowElevation = 4.dp) { Row(Modifier.padding(start = 16.dp, top = 8.dp, bottom = 8.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) { Text(message, Modifier.weight(1f), color = content); IconButton(onClick = dismiss) { Icon(Icons.Outlined.Close, if (error) "Закрыть ошибку" else "Закрыть сообщение", tint = content) } } } }
@Composable private fun EmptyState(icon: ImageVector, title: String, subtitle: String) { Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) { Icon(icon, null, Modifier.size(54.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant); Spacer(Modifier.height(14.dp)); Text(title, style = MaterialTheme.typography.titleLarge); Text(subtitle, Modifier.padding(top = 6.dp, start = 24.dp, end = 24.dp), textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant) } }
@Composable private fun Confirm(title: String, text: String, yes: () -> Unit, no: () -> Unit) { AlertDialog(onDismissRequest = no, title = { Text(title) }, text = { Text(text) }, confirmButton = { Button(onClick = yes) { Text("Продолжить") } }, dismissButton = { TextButton(onClick = no) { Text("Отмена") } }) }
