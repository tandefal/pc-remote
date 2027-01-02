package dev.pcremote.app

import android.accessibilityservice.AccessibilityService
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Rect
import android.os.Bundle
import android.os.SystemClock
import android.util.Base64
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.activity.compose.setContent
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import dev.pcremote.app.data.*
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import kotlinx.coroutines.launch
import java.io.File
import java.security.KeyStore
import java.security.cert.CertificateFactory
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory

@RunWith(AndroidJUnit4::class)
class IntegrationTest {
    @Test fun httpsPairingKeystoreAndUi() {
        val args = InstrumentationRegistry.getArguments()
        val computer = DiscoveredComputer(args.getString("id")!!, "Проверка PC Remote", args.getString("host") ?: "10.0.2.2", args.getString("port")!!.toInt(), args.getString("cert")!!)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val api = ApiClient(context)
        api.probe(computer)
        try { api.probe(computer.copy(id = "wrong-computer")); fail("Wrong computer identity accepted") } catch (e: LocalConnectionException) { assertTrue(e.message.orEmpty().contains("идентификатор", ignoreCase = true)) }
        try { api.probe(computer.copy(certificateSha256 = "00".repeat(32))); fail("Invalid TLS pin accepted") } catch (e: LocalConnectionException) { assertTrue(e.message.orEmpty().contains("TLS", ignoreCase = true)) }
        val credentials = api.pair(computer, args.getString("secret")!!, "Android emulator test").copy(fixedAddress = true)
        assertEquals(computer.id, credentials.id)
        assertEquals(computer.name, api.health(credentials))
        api.authCheck(credentials)
        api.apps(credentials)
        val programs = api.processes(credentials)
        assertTrue(programs.size > 5 && programs.all { it.name.isNotBlank() && it.cpu in 0.0..100.0 && it.memory >= 0 })
        var relay: Relay? = null
        kotlinx.coroutines.runBlocking {
            kotlinx.coroutines.withTimeout(15_000) {
                val received = kotlinx.coroutines.CompletableDeferred<Unit>()
                val stream = launch {
                    api.events(credentials) { snapshot ->
                        assertEquals(credentials.id, snapshot.getString("computerId"))
                        assertNotNull(snapshot.getJSONArray("apps"))
                        val metrics = parseMonitoring(snapshot.getJSONObject("monitoring"))
                        assertTrue(metrics.cpu.name.isNotBlank())
                        assertNotNull(metrics.memory)
                        relay = snapshot.optJSONObject("relay")?.let { Relay(it.getString("url"), it.getString("key")) }
                        received.complete(Unit)
                    }
                }
                try { received.await() } finally { stream.cancel(); stream.join() }
            }
            try {
                kotlinx.coroutines.withTimeout(10_000) { api.events(credentials.copy(token = "invalid")) { fail("Unauthorized stream") } }
                fail("Invalid stream token accepted")
            } catch (e: ApiException) { assertEquals(401, e.status) }
        }
        try { api.authCheck(credentials.copy(token = "invalid")); fail("Invalid token accepted") } catch (e: ApiException) { assertEquals(401, e.status) }
        try { api.health(credentials.copy(certificateSha256 = "00".repeat(32))); fail("Invalid TLS pin accepted") } catch (e: LocalConnectionException) { assertTrue(e.message.orEmpty().contains("TLS", ignoreCase = true)) }
        try { api.pair(computer, args.getString("secret")!!, "Replay"); fail("Pairing replay accepted") } catch (e: ApiException) { assertEquals(401, e.status) }
        val prefs = SecurePreferences(context)
        try {
            prefs.save(credentials)
            assertEquals(credentials, SecurePreferences(context).load())
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                lateinit var vm: MainViewModel
                scenario.onActivity { vm = androidx.lifecycle.ViewModelProvider(it)[MainViewModel::class.java] }
                fun awaitOnline() {
                    for (attempt in 0 until 150) {
                        if (vm.state.value.online) return
                        Thread.sleep(100)
                    }
                    fail("Состояние ПК не получено")
                }
                awaitOnline()
                scenario.moveToState(androidx.lifecycle.Lifecycle.State.CREATED)
                assertFalse(vm.state.value.online)
                assertTrue(vm.state.value.apps.isEmpty())
                assertNull(vm.state.value.monitoring)
                assertTrue(vm.state.value.history.isEmpty())
                scenario.moveToState(androidx.lifecycle.Lifecycle.State.RESUMED)
                awaitOnline()
                assertFalse(vm.state.value.remote)
                controlScreen(scenario, vm, "home")
            }
            args.getString("relayCa")?.let { ca ->
                trust(ca)
                // Дома по этому адресу никого нет: остаётся посредник, о котором компьютер сообщил раньше
                val away = credentials.copy(host = "10.255.255.1", relay = relay!!)
                val started = SystemClock.elapsedRealtime()
                api.authCheck(away)
                assertTrue(api.isRemote(away))
                assertTrue("Посредника не стали дожидаться из-за молчащей домашней сети", SystemClock.elapsedRealtime() - started < 4_000)
                try { api.command(away, "/api/v1/apps/unknown/terminate"); fail("Unknown app terminated") } catch (e: ApiException) { assertEquals(409, e.status) }
                try { api.authCheck(away.copy(relay = relay!!.copy(key = "0".repeat(64)))); fail("Unknown relay key accepted") }
                catch (e: LocalConnectionException) { assertTrue(e.message.orEmpty(), e.message.orEmpty().contains("не узнал ключ")) }
                prefs.save(away)
                assertEquals(away, SecurePreferences(context).load())
                ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                    lateinit var vm: MainViewModel
                    scenario.onActivity { vm = androidx.lifecycle.ViewModelProvider(it)[MainViewModel::class.java] }
                    await("связь через посредника") { vm.state.value.online && vm.state.value.remote }
                    controlScreen(scenario, vm, "away")
                }
                prefs.save(credentials)
            }
            val raw = context.getSharedPreferences("secure", android.content.Context.MODE_PRIVATE)
            val encrypted = raw.getString("data", null)!!
            raw.edit().putString("data", "broken").commit()
            try { prefs.loadAll(); fail("Corrupt storage accepted") } catch (_: java.io.IOException) { }
            try { prefs.save(credentials); fail("Corrupt storage overwritten") } catch (_: java.io.IOException) { }
            assertEquals("broken", raw.getString("data", null))
            raw.edit().putString("data", encrypted).commit()
            assertEquals(credentials, prefs.load())
        } finally { prefs.clear() }
    }

    @Test fun touchesMapToTheMonitor() {
        // Экран 1000×1000, монитор 2:1 вписан по ширине: сверху и снизу пусто по 250
        val whole = Viewport(Size(1000f, 1000f), 2f)
        assertEquals(Offset(.25f, .5f), whole.monitorPoint(Offset(250f, 500f)))
        assertEquals(Offset(1f, 0f), whole.monitorPoint(Offset(1200f, 100f)))
        // Щипок держит точку под пальцами и не даёт картинке уйти за край
        val anchor = Offset(300f, 400f)
        val zoomed = whole.transformed(anchor, Offset.Zero, 4f)
        val (before, after) = whole.monitorPoint(anchor) to zoomed.monitorPoint(anchor)
        assertEquals(before.x, after.x, .001f); assertEquals(before.y, after.y, .001f)
        assertEquals(Offset(0f, 0f), zoomed.transformed(anchor, Offset(9000f, 9000f), 1f).monitorPoint(Offset.Zero))
        assertEquals(whole, zoomed.transformed(anchor, Offset(70f, 50f), .01f))
    }

    @Test fun typedTextIsCorrectedInPlace() {
        // Впереди всегда пробел-якорь. Слева — что было в строке ввода, справа — что стало
        assertEquals(0 to "п", correction(" ", " п"))
        assertEquals(1 to "ог", correction(" пра", " прог"))
        assertEquals("Исправленное клавиатурой слово", 3 to "вет", correction(" преет", " привет").let { it.first to it.second.takeLast(3) })
        assertEquals("Эмодзи стирается одним нажатием", 1 to "", correction(" да😀", " да"))
        assertEquals("Общая половинка знака — не общее начало", 1 to "😁", correction(" 😀", " 😁"))
        assertEquals("Поле пустое, а на компьютере есть что стереть", 1 to "", correction(" ", ""))
        assertEquals("Вместе со словом исчез и якорь", 2 to "", correction(" да", ""))
        assertEquals("Клавиатура заменила всё, вместе с якорем", 2 to "Да", correction(" да", "Да"))
        assertEquals(0 to "", correction(" да", " да"))
    }

    /** Настоящая клавиатура присылает несколько правок за один кадр и стирает, когда поле уже пустое. */
    @Test fun everyKeyReachesTheComputerOnce() {
        val computer = StringBuilder("Было ")
        val line = TextFieldState(ANCHOR)
        var online = true
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            lateinit var root: View
            scenario.onActivity { activity ->
                root = activity.window.decorView
                activity.setContent {
                    TypingLine(line, { erase, text ->
                        if (online) { repeat(erase) { computer.setLength(computer.offsetByCodePoints(computer.length, -1)) }; computer.append(text) }
                        online
                    }, {}, {})
                }
            }
            var connection: InputConnection? = null
            await("поле ввода") { onMain { connection = root.findFocus()?.onCreateInputConnection(EditorInfo()) }; connection != null }
            val keyboard = connection!!
            onMain { for (text in listOf("П", "Пр", "При", "Привет")) keyboard.setComposingText(text, 1); keyboard.finishComposingText() }
            assertEquals("Было Привет", computer.toString())
            fun erase() { keyboard.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL)); keyboard.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL)) }
            repeat(6) { onMain(::erase); Thread.sleep(50) }
            await("слово стёрто", 3) { onMain { computer.toString() } == "Было " }
            // Поле пустое, и правка в нём перезапустила бы клавиатуру: стирание уходит сразу, обоими способами
            assertEquals("Был", onMain { erase(); keyboard.deleteSurroundingText(1, 0); computer.toString() })
            onMain { keyboard.commitText("ина", 1) }
            assertEquals("Былина", computer.toString())
            // Щелчок или Enter очистили строку, и следующая буква пришла раньше перерисовки: прежнее слово не набирается снова
            onMain { line.setTextAndPlaceCursorAtEnd(ANCHOR); keyboard.commitText("?", 1) }
            assertEquals("Былина?", computer.toString())
            online = false
            onMain { keyboard.commitText("!", 1) }
            assertEquals("Без связи текст не принимается", "Былина?" to "$ANCHOR?", computer.toString() to line.text.toString())
        }
    }

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private fun await(what: String, seconds: Int = 15, ready: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + seconds * 1000
        while (!ready()) { if (SystemClock.elapsedRealtime() > deadline) fail("Не дождались: $what"); Thread.sleep(50) }
    }
    private fun <T> onMain(read: () -> T): T { var value: T? = null; instrumentation.runOnMainSync { value = read() }; @Suppress("UNCHECKED_CAST") return value as T }
    private fun video(view: View): TextureView? = view as? TextureView ?: (view as? ViewGroup)?.let { group -> (0 until group.childCount).firstNotNullOfOrNull { video(group.getChildAt(it)) } }
    private fun node(from: AccessibilityNodeInfo? = instrumentation.uiAutomation.rootInActiveWindow, fits: (AccessibilityNodeInfo) -> Boolean): AccessibilityNodeInfo? =
        from?.takeIf(fits) ?: (0 until (from?.childCount ?: 0)).firstNotNullOfOrNull { node(from!!.getChild(it), fits) }
    private fun node(name: String) = node { it.contentDescription?.toString() == name || it.text?.toString() == name }
    private fun click(name: String) {
        await("кнопка «$name»") { node(name) != null }
        var target = node(name)
        while (target != null && !target.isClickable) target = target.parent
        assertTrue("«$name» не нажимается", target!!.performAction(AccessibilityNodeInfo.ACTION_CLICK))
    }
    private fun touch(down: Long, action: Int, vararg points: Pair<Float, Float>) {
        val properties = Array(points.size) { MotionEvent.PointerProperties().apply { id = it; toolType = MotionEvent.TOOL_TYPE_FINGER } }
        val coordinates = Array(points.size) { MotionEvent.PointerCoords().apply { x = points[it].first; y = points[it].second; pressure = 1f; size = 1f } }
        val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, points.size, properties, coordinates, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0)
        assertTrue(instrumentation.uiAutomation.injectInputEvent(event, true))
    }

    /** Картинка, касания, щипок, второй монитор, поворот. Экран компьютера в тесте нарисован, курсор на нём — красный квадрат. */
    private fun controlScreen(scenario: ActivityScenario<MainActivity>, vm: MainViewModel, name: String) {
        onMain { vm.select(Page.SCREEN) }
        lateinit var root: View
        scenario.onActivity { root = it.window.decorView }
        fun picture() = onMain { video(root) }
        fun red(x: Float, y: Float): Boolean = onMain {
            val bitmap = video(root)?.bitmap ?: return@onMain false
            val color = bitmap.getPixel((bitmap.width * x).toInt().coerceIn(0, bitmap.width - 1), (bitmap.height * y).toInt().coerceIn(0, bitmap.height - 1))
            Color.red(color) > 170 && Color.green(color) < 110 && Color.blue(color) < 110
        }
        /** Касается точки экрана и возвращает, куда встал курсор: середина красного пятна в долях картинки. */
        fun tap(x: Float, y: Float): Offset {
            val down = SystemClock.uptimeMillis()
            touch(down, MotionEvent.ACTION_DOWN, x to y)
            touch(down, MotionEvent.ACTION_UP, x to y)
            Thread.sleep(800)
            val bitmap = onMain { video(root)!!.bitmap!! }
            val spots = (0 until bitmap.height step 3).flatMap { row -> (0 until bitmap.width step 3).map { Offset(it.toFloat(), row.toFloat()) } }
                .filter { val color = bitmap.getPixel(it.x.toInt(), it.y.toInt()); Color.red(color) > 170 && Color.green(color) < 110 && Color.blue(color) < 110 }
            return Offset(spots.map { it.x }.average().toFloat() / bitmap.width, spots.map { it.y }.average().toFloat() / bitmap.height)
        }
        /** Место картинки на экране телефона, когда она перестала двигаться: панели Android уезжают не сразу. */
        fun placed(): Pair<IntArray, Pair<Int, Int>> {
            fun read() = onMain { val view = video(root)!!; IntArray(2).also(view::getLocationOnScreen) to (view.width to view.height) }
            var (known, since) = read() to SystemClock.elapsedRealtime()
            await("картинка на месте") {
                val now = read()
                if (!now.first.contentEquals(known.first) || now.second != known.second) { known = now; since = SystemClock.elapsedRealtime() }
                SystemClock.elapsedRealtime() - since > 700
            }
            return known
        }
        /** Проводит пальцем от середины к точке картинки и ждёт там курсор. */
        fun drag(x: Float, y: Float) {
            val (place, size) = placed()
            fun at(px: Float, py: Float) = place[0] + size.first * px to place[1] + size.second * py
            val down = SystemClock.uptimeMillis()
            touch(down, MotionEvent.ACTION_DOWN, at(.5f, .5f))
            for (step in 1..8) { Thread.sleep(16); touch(down, MotionEvent.ACTION_MOVE, at(.5f + (x - .5f) * step / 8, .5f + (y - .5f) * step / 8)) }
            touch(down, MotionEvent.ACTION_UP, at(x, y))
            val sent = SystemClock.elapsedRealtime()
            await("курсор в точке $x, $y") { red(x, y) }
            println("$name: курсор на месте через ${SystemClock.elapsedRealtime() - sent} мс")
        }
        await("картинка") { vm.screen.value.monitor != null && picture()?.isAvailable == true }
        val (first, second) = vm.screen.value.monitors
        assertEquals(first.id, vm.screen.value.monitor)
        drag(.3f, .4f)
        save("$name-portrait")

        // Щипок приближает картинку, а курсор остаётся на прежнем месте монитора
        val (place, size) = placed()
        val (cx, cy) = place[0] + size.first * .3f to place[1] + size.second * .4f
        val down = SystemClock.uptimeMillis()
        touch(down, MotionEvent.ACTION_DOWN, cx - 40 to cy)
        touch(down, MotionEvent.ACTION_POINTER_DOWN or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), cx - 40 to cy, cx + 40 to cy)
        for (step in 1..10) { Thread.sleep(16); touch(down, MotionEvent.ACTION_MOVE, cx - 40 - step * 12 to cy, cx + 40 + step * 12 to cy) }
        touch(down, MotionEvent.ACTION_POINTER_UP or (1 shl MotionEvent.ACTION_POINTER_INDEX_SHIFT), cx - 160 to cy, cx + 160 to cy)
        touch(down, MotionEvent.ACTION_UP, cx - 160 to cy)
        Thread.sleep(400)
        assertTrue("Щипок сдвинул курсор", red(.3f, .4f))
        save("$name-zoomed")
        // Пальцы разошлись вчетверо — и на столько же точнее стал каждый сдвиг
        val (near, far) = tap(cx, cy) to tap(cx + 240, cy + 120)
        assertEquals(60f / size.first, far.x - near.x, .004f)
        assertEquals(30f / size.second, far.y - near.y, .006f)

        click("Двойной щелчок"); click("Правая кнопка мыши"); click("Копировать"); click("Win+D")
        // Клавиатура телефона: набор, правка слова, эмодзи, Enter и стирание того, что было на компьютере раньше
        fun keyboardShown() = onMain { ViewCompat.getRootWindowInsets(root)?.isVisible(WindowInsetsCompat.Type.ime()) == true }
        fun openKeyboard() { click("Клавиатура"); await("клавиатура телефона", ready = ::keyboardShown) }
        fun closeKeyboard() { instrumentation.uiAutomation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK); await("клавиатура убрана") { node("Клавиатура") != null } }
        openKeyboard()
        for (text in listOf("Привет", "Приветик 😀", "Привет!")) {
            val typed = Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) }
            assertTrue(node { it.isEditable }!!.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, typed))
            Thread.sleep(300)
        }
        save("$name-typing")
        instrumentation.sendKeyDownUpSync(KeyEvent.KEYCODE_ENTER)
        instrumentation.sendKeyDownUpSync(KeyEvent.KEYCODE_DEL)
        closeKeyboard()
        assertEquals("Назад закрыло не клавиатуру, а экран", Page.SCREEN, vm.state.value.page)
        click(second.name)
        await("второй монитор") { vm.screen.value.monitor == second.id && picture()!!.let { it.height > it.width } }
        drag(.5f, .7f)
        save("$name-second")
        click(first.name)
        await("первый монитор") { vm.screen.value.monitor == first.id && picture()!!.let { it.width > it.height } }

        // Поворот не обрывает сеанс, даже с открытой клавиатурой, и набранное остаётся на виду
        val session = vm.remote
        openKeyboard()
        click("Повернуть горизонтально")
        await("альбомный режим") { onMain { root.resources.configuration.orientation } == Configuration.ORIENTATION_LANDSCAPE }
        Thread.sleep(1000)
        if (!keyboardShown()) openKeyboard() // Android 17 при повороте закрывает её сам
        await("строка над клавиатурой") {
            val line = Rect().also { bounds -> node { it.isEditable }?.getBoundsInScreen(bounds) }
            keyboardShown() && line.height() >= 47 * root.resources.displayMetrics.density
        }
        Thread.sleep(700)
        save("$name-landscape-typing")
        closeKeyboard()
        drag(.8f, .25f)
        assertSame("Сеанс начался заново", session, vm.remote)
        save("$name-landscape")
        click("Повернуть вертикально")
        await("книжный режим") { onMain { root.resources.configuration.orientation } == Configuration.ORIENTATION_PORTRAIT }
        onMain { vm.select(Page.APPS) }
        await("сеанс закрыт") { vm.remote == null }
        click("Процессы")
        await("список процессов") { vm.programs.value?.isNotEmpty() == true && node("Память") != null }
        Thread.sleep(2500)
        save("$name-processes")
        onMain { vm.select(Page.HOME) }
        Thread.sleep(400)
        save("$name-main")
    }

    private fun save(name: String) {
        val folder = instrumentation.targetContext.getExternalFilesDir(null)!!
        File(folder, "$name.png").outputStream().use { instrumentation.uiAutomation.takeScreenshot().compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /** Посредник в проверке — с сертификатом своего центра: в приложении доверие общее, системное. */
    private fun trust(der: String) {
        val ca = CertificateFactory.getInstance("X.509").generateCertificate(Base64.decode(der, Base64.DEFAULT).inputStream())
        val store = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null); setCertificateEntry("relay", ca) }
        val managers = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply { init(store) }.trustManagers
        HttpsURLConnection.setDefaultSSLSocketFactory(SSLContext.getInstance("TLS").apply { init(null, managers, null) }.socketFactory)
    }
}
