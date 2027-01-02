package dev.pcremote.app

import android.content.pm.ActivityInfo
import android.os.SystemClock
import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnectionWrapper
import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.AndroidEmbeddedExternalSurface
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.insert
import androidx.compose.foundation.text.input.placeCursorAtEnd
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.ScreenRotation
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.toSize
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import dev.pcremote.app.data.RemoteScreen
import dev.pcremote.app.data.ScreenState

private class Shortcut(val label: String, val action: String, keys: String) { val keys = keys.split(' ') }

/** По четыре в ряд, на боковой панели — по два. */
private val SHORTCUTS = listOf(
    Shortcut("Enter", "Ввод", "enter"), Shortcut("Esc", "Отмена", "esc"), Shortcut("Win", "Пуск", "win"), Shortcut("Alt+Tab", "Прошлое окно", "alt tab"),
    Shortcut("Ctrl+C", "Копировать", "ctrl c"), Shortcut("Ctrl+V", "Вставить", "ctrl v"), Shortcut("Ctrl+X", "Вырезать", "ctrl x"), Shortcut("Ctrl+Z", "Вернуть", "ctrl z"),
    Shortcut("Ctrl+A", "Выделить всё", "ctrl a"), Shortcut("Ctrl+S", "Сохранить", "ctrl s"), Shortcut("Win+D", "Рабочий стол", "win d"), Shortcut("Win+Tab", "Все окна", "win tab"),
    Shortcut("Backspace", "Стереть", "backspace"), Shortcut("Del", "Удалить", "delete"), Shortcut("Пробел", "Пауза видео", "space"), Shortcut("Tab", "Дальше", "tab"),
    Shortcut("↑", "Вверх", "up"), Shortcut("↓", "Вниз", "down"), Shortcut("←", "Влево", "left"), Shortcut("→", "Вправо", "right"),
    Shortcut("PgUp", "Выше", "pageup"), Shortcut("PgDn", "Ниже", "pagedown"), Shortcut("F5", "Обновить", "f5"), Shortcut("F11", "Весь экран", "f11"),
    Shortcut("Alt+F4", "Закрыть окно", "alt f4"), Shortcut("Ctrl+W", "Закрыть вкладку", "ctrl w"), Shortcut("Win+E", "Проводник", "win e"), Shortcut("Ctrl+Shift+Esc", "Диспетчер", "ctrl shift esc")
)
private val SIDE = 208.dp

/** Экран компьютера. Палец на картинке ставит курсор, два пальца меняют масштаб, кнопки мыши и клавиши — на панели. */
@Composable internal fun ScreenPage(vm: MainViewModel) {
    val screen by vm.screen.collectAsStateWithLifecycle()
    val activity = LocalActivity.current
    val view = LocalView.current
    BackHandler { vm.select(Page.HOME) }
    DisposableEffect(Unit) {
        view.keepScreenOn = true
        onDispose {
            view.keepScreenOn = false
            activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black)) {
        val wide = maxWidth > maxHeight
        DisposableEffect(wide) {
            val bars = activity?.window?.let { WindowCompat.getInsetsController(it, view) }
            bars?.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (wide) bars?.hide(WindowInsetsCompat.Type.systemBars())
            onDispose { bars?.show(WindowInsetsCompat.Type.systemBars()) }
        }
        // Картинка всегда стоит на своём месте в разметке: переставь её в другую строку — и при повороте видео началось бы заново.
        Layout(modifier = Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing), content = {
            Picture(screen, vm)
            TopBar(screen, vm, wide) {
                activity?.requestedOrientation = if (wide) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            }
            Controls(vm, wide)
        }) { (picture, bar, controls), space ->
            val side = if (wide) SIDE.roundToPx() else space.maxWidth
            val top = bar.measure(Constraints.fixedWidth(side))
            // При повороте клавиатура на миг занимает всю высоту
            val below = (space.maxHeight - top.height).coerceAtLeast(0)
            val panel = controls.measure(if (wide) Constraints.fixed(side, below) else Constraints(side, side, 0, below * 55 / 100))
            val image = picture.measure(if (wide) Constraints.fixed(space.maxWidth - side, space.maxHeight) else Constraints.fixed(side, below - panel.height))
            layout(space.maxWidth, space.maxHeight) {
                image.place(0, if (wide) 0 else top.height)
                top.place(space.maxWidth - side, 0)
                panel.place(space.maxWidth - side, if (wide) top.height else space.maxHeight - panel.height)
            }
        }
    }
}

@Composable private fun TopBar(screen: ScreenState, vm: MainViewModel, wide: Boolean, rotate: () -> Unit) {
    val monitors: @Composable () -> Unit = {
        if (screen.monitors.size > 1) screen.monitors.forEach { monitor ->
            FilterChip(selected = monitor.id == screen.monitor, onClick = { vm.showMonitor(monitor.id) },
                label = { Text(if (wide) monitor.name.substringAfterLast(' ') else monitor.name) },
                modifier = Modifier.semantics { contentDescription = monitor.name })
        }
    }
    Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = { vm.select(Page.HOME) }) { Icon(Icons.AutoMirrored.Outlined.ArrowBack, "Назад", tint = Color.White) }
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(if (wide) 0.dp else 8.dp)) { monitors() }
        IconButton(onClick = rotate) { Icon(Icons.Outlined.ScreenRotation, if (wide) "Повернуть вертикально" else "Повернуть горизонтально", tint = Color.White) }
    }
}

@Composable private fun Picture(screen: ScreenState, vm: MainViewModel) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val aspect = if (screen.height > 0) screen.width.toFloat() / screen.height else 16f / 9f
    var viewport by remember { mutableStateOf(Viewport()) }
    Box(
        Modifier.clipToBounds()
            .onSizeChanged { viewport = viewport.copy(area = it.toSize()).inside() }
            .pointerInput(Unit) {
                awaitEachGesture {
                    val first = awaitFirstDown()
                    var last = first.position
                    var sent: Offset? = null
                    var pinch = false
                    do {
                        // Второй палец отстаёт от первого на мгновение: без этой паузы щипок сдвигал бы курсор. Если палец лежит
                        // неподвижно, новых событий нет, и после паузы решает последнее.
                        val event = if (pinch || sent != null) awaitPointerEvent() else withTimeoutOrNull(PINCH_DELAY) { awaitPointerEvent() } ?: currentEvent
                        val pressed = event.changes.filter { it.pressed }
                        if (pressed.size > 1) {
                            pinch = true
                            viewport = viewport.transformed(event.calculateCentroid(useCurrent = false), event.calculatePan(), event.calculateZoom())
                        } else if (!pinch) {
                            event.changes.firstOrNull { it.id == first.id }?.let { last = it.position }
                            if (last != sent && (pressed.isEmpty() || SystemClock.uptimeMillis() - first.uptimeMillis >= PINCH_DELAY)) {
                                sent = last
                                viewport.monitorPoint(last).let { vm.remote?.move(it.x, it.y) }
                            }
                        }
                        event.changes.forEach { it.consume() }
                    } while (pressed.isNotEmpty())
                }
            }
            .semantics { contentDescription = "Экран компьютера. Проведите пальцем, чтобы поставить курсор, двумя пальцами — чтобы приблизить" },
        contentAlignment = Alignment.Center
    ) {
        // Другой монитор или разрешение: увеличенный кусок прежней картинки там ничего не значит
        LaunchedEffect(screen.monitor, aspect) { viewport = Viewport(viewport.area, aspect) }
        AndroidEmbeddedExternalSurface(Modifier.aspectRatio(aspect).graphicsLayer {
            scaleX = viewport.zoom; scaleY = viewport.zoom
            translationX = viewport.shift.x; translationY = viewport.shift.y
        }) {
            onSurface { surface, _, _ -> lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { vm.watchScreen(surface) } }
        }
        if (screen.monitor == null) Column(
            Modifier.fillMaxSize().background(Color.Black).padding(24.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically)
        ) {
            CircularProgressIndicator()
            Text(screen.problem ?: "Подключаемся к экрану…", color = Color.White, textAlign = TextAlign.Center)
        }
    }
}
private const val PINCH_DELAY = 80L

/** Где картинка в окне просмотра: вписана целиком, увеличена в [zoom] раз и сдвинута от середины на [shift]. */
internal data class Viewport(val area: Size = Size.Zero, val aspect: Float = 16f / 9f, val zoom: Float = 1f, val shift: Offset = Offset.Zero) {
    private val picture: Size
        get() = (if (area.width / aspect <= area.height) Size(area.width, area.width / aspect) else Size(area.height * aspect, area.height)) * zoom

    /** Точка монитора под пальцем: доли ширины и высоты. */
    fun monitorPoint(touch: Offset): Offset {
        val x = (touch.x - area.width / 2 - shift.x) / picture.width + .5f
        val y = (touch.y - area.height / 2 - shift.y) / picture.height + .5f
        return Offset(if (x.isFinite()) x.coerceIn(0f, 1f) else .5f, if (y.isFinite()) y.coerceIn(0f, 1f) else .5f)
    }

    /** Точка между пальцами остаётся под ними. */
    fun transformed(centroid: Offset, pan: Offset, change: Float): Viewport {
        val scaled = copy(zoom = (zoom * change).coerceIn(1f, 8f))
        val anchor = centroid - Offset(area.width / 2, area.height / 2)
        return scaled.copy(shift = anchor - (anchor - shift) * (scaled.zoom / zoom) + pan).inside()
    }

    /** Картинка не уходит за край окна; поменьше него — стоит посередине. */
    fun inside(): Viewport {
        val (x, y) = ((picture.width - area.width) / 2).coerceAtLeast(0f) to ((picture.height - area.height) / 2).coerceAtLeast(0f)
        return copy(shift = Offset(shift.x.coerceIn(-x, x), shift.y.coerceIn(-y, y)))
    }
}

@Composable private fun Controls(vm: MainViewModel, wide: Boolean) {
    val scheme = MaterialTheme.colorScheme
    var typing by rememberSaveable { mutableStateOf(false) }
    val line = remember { TextFieldState(ANCHOR) }
    val forget = { line.setTextAndPlaceCursorAtEnd(ANCHOR) }
    // Щелчок или клавиша могли увести курсор на компьютере в другое место: набранное раньше там уже не исправить
    val act = { action: (RemoteScreen) -> Unit -> forget(); vm.remote?.let(action); Unit }
    // В альбомном режиме над клавиатурой телефона хватает места только на кнопки мыши и строку
    val tight = wide && typing
    Column(
        Modifier.background(scheme.background, if (wide) MaterialTheme.shapes.large else MaterialTheme.shapes.extraLarge).padding(if (tight) 6.dp else 12.dp),
        verticalArrangement = Arrangement.spacedBy(if (tight) 6.dp else 10.dp)
    ) {
        Row((if (tight) Modifier.weight(1f, fill = false) else Modifier).fillMaxWidth().height(if (wide) 64.dp else 76.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MouseKey("ЛКМ", "Левая кнопка мыши", Modifier.weight(1f), { down -> act { it.press("left", down) } })
            MouseKey("ПКМ", "Правая кнопка мыши", Modifier.weight(1f), { down -> act { it.press("right", down) } })
            MouseKey("ЛКМ ×2", "Двойной щелчок", Modifier.weight(1f), { down -> if (down) act(RemoteScreen::doubleClick) })
        }
        if (typing) TypingLine(line, { erase, text -> vm.remote?.type(erase, text) != null }, { act { it.keys(listOf("enter")) } }) { typing = false; forget() }
        else Surface(onClick = { typing = true }, shape = MaterialTheme.shapes.medium, color = scheme.primaryContainer, modifier = Modifier.fillMaxWidth().height(48.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Keyboard, null)
                KeyText("Клавиатура", MaterialTheme.typography.labelLarge, scheme.onPrimaryContainer)
            }
        }
        if (!tight) Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            SHORTCUTS.chunked(if (wide) 2 else 4).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    row.forEach { shortcut ->
                        Surface(onClick = { act { it.keys(shortcut.keys) } }, shape = MaterialTheme.shapes.medium, color = scheme.surfaceVariant, modifier = Modifier.weight(1f)) {
                            Column(Modifier.padding(horizontal = 6.dp, vertical = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                                KeyText(shortcut.label, MaterialTheme.typography.labelLarge, scheme.onSurface)
                                KeyText(shortcut.action, MaterialTheme.typography.labelSmall, scheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Перед набранным всегда стоит пробел: стирание в пустом поле клавиатура телефона не показывает, а на компьютере ещё есть что стереть. */
internal const val ANCHOR = " "

/** Сколько знаков стереть перед курсором компьютера и что набрать, чтобы там стало то же, что в строке ввода. */
internal fun correction(before: String, after: String): Pair<Int, String> {
    val (was, now) = before.removePrefix(ANCHOR) to after.removePrefix(ANCHOR)
    if (was.isEmpty() && after.isEmpty()) return 1 to ""
    val same = was.commonPrefixWith(now)
    return was.codePointCount(same.length, was.length) to now.substring(same.length)
}

/**
 * Клавиатура не запоминает набранное: это может быть пароль для сайта на компьютере. Стирание сначала предлагается [erase]:
 * правка самого поля, когда оно пустое, перезапустила бы клавиатуру, и удерживаемая кнопка стёрла бы только один знак.
 */
@OptIn(ExperimentalComposeUiApi::class)
private fun phoneKeyboard(erase: () -> Boolean) = PlatformTextInputInterceptor { request, next ->
    next.startInputMethod { info ->
        val field = request.createInputConnection(info)
        info.imeOptions = info.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        object : InputConnectionWrapper(field, false) {
            override fun deleteSurroundingText(before: Int, after: Int) = before > 0 && erase() || super.deleteSurroundingText(before, after)
            override fun sendKeyEvent(event: KeyEvent) =
                event.keyCode == KeyEvent.KEYCODE_DEL && event.action == KeyEvent.ACTION_DOWN && erase() || super.sendKeyEvent(event)
        }
    }
}

/**
 * Строка ввода с клавиатурой телефона. Каждая правка сразу уходит компьютеру через [send], который отвечает, есть ли связь;
 * сама строка нужна, чтобы клавиатура могла исправить последнее слово.
 */
@OptIn(ExperimentalComposeUiApi::class, ExperimentalLayoutApi::class)
@Composable internal fun TypingLine(line: TextFieldState, send: (Int, String) -> Boolean, enter: () -> Unit, close: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val focus = remember { FocusRequester() }
    val visible = WindowInsets.isImeVisible
    var opened by remember { mutableStateOf(false) }
    val keyboard = remember { phoneKeyboard { line.text.contentEquals(ANCHOR) && send(1, "") } }
    val edit = remember {
        InputTransformation {
            val (erase, text) = correction(originalText.toString(), toString())
            if (erase == 0 && text.isEmpty() || send(erase, text)) {
                if (!asCharSequence().startsWith(ANCHOR)) insert(0, ANCHOR)
                // Курсор компьютера стоит после набранного, поэтому и здесь он всегда в конце
                placeCursorAtEnd()
            } else revertAllChanges()
        }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    LaunchedEffect(visible) { if (visible) opened = true else if (opened) close() }
    InterceptPlatformTextInput(keyboard) {
        BasicTextField(
            line,
            Modifier.fillMaxWidth().height(48.dp).focusRequester(focus).semantics { contentDescription = "Текст для компьютера" },
            inputTransformation = edit,
            textStyle = MaterialTheme.typography.bodyLarge.copy(color = scheme.onSurface),
            keyboardOptions = KeyboardOptions(KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Go),
            onKeyboardAction = { enter() },
            lineLimits = TextFieldLineLimits.SingleLine,
            cursorBrush = SolidColor(scheme.primary),
            decorator = { field -> Box(Modifier.border(1.dp, scheme.primary, MaterialTheme.shapes.medium).padding(horizontal = 14.dp), contentAlignment = Alignment.CenterStart) {
                if (line.text.contentEquals(ANCHOR)) Text("Печатайте…", style = MaterialTheme.typography.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                field()
            } }
        )
    }
}

/** Подпись клавиши: длинная или с крупным системным шрифтом ужимается, а не обрезается. */
@Composable private fun KeyText(text: String, style: TextStyle, color: Color) =
    BasicText(text, style = style.copy(color = color), maxLines = 1, softWrap = false, autoSize = TextAutoSize.StepBased(minFontSize = 7.sp, maxFontSize = style.fontSize))

/** Кнопка мыши работает как настоящая: пока её держат, второй палец на картинке перетаскивает. */
@Composable private fun MouseKey(label: String, name: String, modifier: Modifier, press: (Boolean) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val shape = MaterialTheme.shapes.large
    var held by remember { mutableStateOf(false) }
    val fill = if (held) listOf(scheme.primary, scheme.primary) else listOf(lerp(scheme.surface, scheme.primary, .34f), lerp(scheme.surface, scheme.primary, .16f))
    Box(
        modifier.fillMaxHeight().clip(shape).background(Brush.verticalGradient(fill)).border(1.dp, scheme.primary.copy(alpha = .45f), shape)
            .pointerInput(Unit) {
                detectTapGestures(onPress = {
                    held = true; press(true)
                    try { tryAwaitRelease() } finally { press(false); held = false }
                })
            }
            .semantics(mergeDescendants = true) { role = Role.Button; contentDescription = name; onClick { press(true); press(false); true } }
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center
    ) { KeyText(label, MaterialTheme.typography.titleMedium, if (held) scheme.onPrimary else scheme.onSurface) }
}
