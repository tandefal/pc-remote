package dev.pcremote.app.data

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import org.json.JSONArray
import org.json.JSONObject
import java.io.Closeable
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

data class RemoteMonitor(val id: String, val name: String, val primary: Boolean)
/** Что показывает компьютер. Пока картинки нет, `monitor` пустой, а причина — в `problem`. */
data class ScreenState(val monitors: List<RemoteMonitor> = emptyList(), val monitor: String? = null, val width: Int = 0, val height: Int = 0, val problem: String? = null)

/**
 * Сеанс экрана. Сообщение — длина (4 байта, старший первый) и содержимое. От компьютера приходит байт вида: 0 — состояние
 * в JSON, 1 — кадр H.264. Компьютеру уходит JSON: курсор, кнопки мыши, клавиши, текст, выбор монитора, подтверждение каждого сообщения.
 */
class RemoteScreen(private val socket: Socket) : Closeable {
    private val input = DataInputStream(socket.getInputStream().buffered(1 shl 16))
    private val output = DataOutputStream(socket.getOutputStream().buffered())
    /** Из главного потока в сеть писать нельзя, а порядок действий важен. */
    private val sender = Executors.newSingleThreadExecutor()
    private val position = AtomicReference<JSONObject?>()

    /** Читает, пока сеанс не закроют или связь не оборвётся. Занимает поток целиком. */
    fun run(surface: Surface, onState: (ScreenState) -> Unit) {
        var decoder: Decoder? = null
        var shown = ScreenState()
        try {
            while (true) {
                val length = input.readInt()
                if (length !in 1..MAX_MESSAGE) throw IOException("Компьютер прислал непонятный ответ")
                val body = ByteArray(length).also(input::readFully)
                when (body[0].toInt()) {
                    0 -> {
                        val state = parseScreen(JSONObject(String(body, 1, length - 1)))
                        if (state.monitor != shown.monitor || state.width != shown.width || state.height != shown.height) {
                            decoder?.close()
                            decoder = if (state.monitor == null) null else Decoder(surface, state.width, state.height)
                        }
                        shown = state
                        onState(state)
                    }
                    1 -> decoder?.decode(body, 1, length - 1)
                }
                // По подтверждениям компьютер видит, успевает ли связь и на месте ли телефон
                send(JSONObject().put("type", "shown"))
            }
        } catch (e: IOException) { throw e }
        // Android выключает декодер сам, как только убрана поверхность, а узнать об этом можно лишь по исключению
        catch (e: Exception) { throw IOException("Показ экрана прервался", e) }
        finally {
            decoder?.close()
            close()
        }
    }

    /** Доли ширины и высоты монитора. Если связь не успевает, промежуточные точки пропускаются. */
    fun move(x: Float, y: Float) {
        val point = JSONObject().put("type", "move").put("x", x.toDouble()).put("y", y.toDouble())
        if (position.getAndSet(point) == null) later { position.getAndSet(null)?.let(::write) }
    }
    fun press(button: String, down: Boolean) = send(JSONObject().put("type", "button").put("button", button).put("down", down))
    fun doubleClick() = send(JSONObject().put("type", "doubleClick"))
    /** Стирает [erase] знаков перед курсором компьютера и набирает [text]. Длинная вставка уходит частями: размер сообщения ограничен. */
    fun type(erase: Int, text: String) {
        val parts = text.codePoints().toArray().asIterable().chunked(500) { String(it.toIntArray(), 0, it.size) }
        parts.ifEmpty { listOf("") }.forEachIndexed { index, part -> send(JSONObject().put("type", "text").put("erase", if (index == 0) erase else 0).put("text", part)) }
    }
    fun keys(keys: List<String>) = send(JSONObject().put("type", "keys").put("keys", JSONArray(keys)))
    fun show(monitor: String) = send(JSONObject().put("type", "monitor").put("id", monitor))

    private fun send(message: JSONObject) = later { write(message) }
    private fun later(action: () -> Unit) {
        try { sender.execute { try { action() } catch (_: IOException) { close() } } }
        catch (_: RejectedExecutionException) { }
    }
    private fun write(message: JSONObject) {
        val body = message.toString().toByteArray()
        output.writeInt(body.size)
        output.write(body)
        output.flush()
    }
    override fun close() {
        sender.shutdown()
        runCatching { socket.close() }
    }
    private companion object { const val MAX_MESSAGE = 16 * 1024 * 1024 }
}

fun parseScreen(json: JSONObject): ScreenState {
    fun JSONObject.text(key: String) = if (isNull(key)) null else getString(key)
    val monitors = json.getJSONArray("monitors")
    return ScreenState(
        (0 until monitors.length()).map { monitors.getJSONObject(it).run { RemoteMonitor(getString("id"), getString("name"), getBoolean("primary")) } },
        json.text("monitor"), json.getInt("width"), json.getInt("height"), json.text("problem")
    )
}

/** Декодер H.264 самого телефона: рисует кадры прямо на поверхность, как только они готовы. */
private class Decoder(surface: Surface, width: Int, height: Int) : Closeable {
    private val free = LinkedBlockingQueue<Int>()
    private val thread = HandlerThread("PCRemote-video").apply { start() }
    private val codec = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
    private var time = 0L

    init {
        codec.setCallback(object : MediaCodec.Callback() {
            override fun onInputBufferAvailable(codec: MediaCodec, index: Int) { free.add(index) }
            // Кадр мог прийти уже после закрытия экрана: рисовать его некуда
            override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) { runCatching { codec.releaseOutputBuffer(index, true) } }
            override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) { free.add(BROKEN) }
            override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
        }, Handler(thread.looper))
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, width * height)
        if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        codec.configure(format, surface, null, 0)
        codec.start()
    }

    fun decode(data: ByteArray, offset: Int, length: Int) {
        val index = free.poll(3, TimeUnit.SECONDS) ?: BROKEN
        if (index == BROKEN) throw IOException("Видеодекодер телефона остановился")
        codec.getInputBuffer(index)!!.run { clear(); put(data, offset, length) }
        time += 33_333
        codec.queueInputBuffer(index, 0, length, time, 0)
    }

    override fun close() {
        codec.release()
        thread.quitSafely()
    }
    private companion object { const val BROKEN = -1 }
}
