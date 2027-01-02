package dev.pcremote.app.data

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.Socket
import java.net.SocketImpl
import java.net.URL
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/**
 * Связь с компьютером через посредника. Внешний TLS — до сервера, внутренний, с отпечатком сертификата, — до самого
 * компьютера, поэтому сервер видит только шифр. Отдаёт сокет внутреннего TLS: дальше всё идёт так же, как дома.
 */
internal class RelaySocketFactory(private val relay: Relay, private val computer: SSLSocketFactory) : SSLSocketFactory() {
    override fun createSocket(socket: Socket, host: String, port: Int, autoClose: Boolean): Socket =
        computer.createSocket(tunnel(socket), host, port, true)

    private fun tunnel(socket: Socket): Socket {
        val url = URL(relay.url)
        val outer = HttpsURLConnection.getDefaultSSLSocketFactory().createSocket(socket, url.host, url.defaultedPort(), true) as SSLSocket
        outer.sslParameters = outer.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
        outer.startHandshake()
        outer.outputStream.write("GET ${url.path} HTTP/1.1\r\nHost: ${url.host}:${url.defaultedPort()}\r\nConnection: Upgrade\r\nUpgrade: pc-remote\r\n\r\n".toByteArray())
        val status = outer.inputStream.line()
        if (status.split(' ').getOrNull(1) != "101") throw RelayException("на сервере не включён плагин PC Remote")
        while (outer.inputStream.line().isNotEmpty()) Unit
        outer.outputStream.write("${relay.key}\n".toByteArray())
        when (outer.inputStream.read()) {
            ACCEPTED -> return Tunnel(outer)
            OFFLINE -> throw RelayException("компьютер выключен или без интернета")
            else -> throw RelayException("сервер не узнал ключ, подключитесь дома, чтобы обновить его")
        }
    }

    override fun getDefaultCipherSuites(): Array<String> = computer.defaultCipherSuites
    override fun getSupportedCipherSuites(): Array<String> = computer.supportedCipherSuites
    override fun createSocket(host: String, port: Int): Socket = throw UnsupportedOperationException()
    override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
    override fun createSocket(host: InetAddress, port: Int): Socket = throw UnsupportedOperationException()
    override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()

    private companion object {
        const val ACCEPTED = 1
        const val OFFLINE = 2
    }
}

internal class RelayException(message: String) : IOException(message)

internal fun URL.defaultedPort() = if (port == -1) defaultPort else port

/** Строка HTTP без перевода строки. Читает по байту, чтобы не забрать лишнего у следующего читателя. */
internal fun InputStream.line(): String {
    val text = StringBuilder()
    while (true) {
        val byte = read()
        if (byte == -1) throw java.io.EOFException()
        if (byte == '\n'.code) return text.toString().trimEnd('\r')
        if (text.length >= 8192) throw IOException("Слишком длинный ответ")
        text.append(byte.toChar())
    }
}

/**
 * Обычный сокет поверх внешнего TLS. Своего дескриптора у него нет, и это главное: получив настоящий SSLSocket, Android
 * писал бы внутренний TLS прямо в его дескриптор, мимо внешнего шифрования.
 */
private class Tunnel(private val outer: SSLSocket) : Socket(null as SocketImpl?) {
    override fun getInputStream(): InputStream = outer.inputStream
    override fun getOutputStream(): OutputStream = outer.outputStream
    override fun isConnected() = true
    override fun isClosed() = outer.isClosed
    override fun close() = outer.close()
    override fun setSoTimeout(timeout: Int) { outer.soTimeout = timeout }
    override fun getSoTimeout() = outer.soTimeout
    override fun setTcpNoDelay(on: Boolean) { outer.tcpNoDelay = on }
    override fun getTcpNoDelay() = outer.tcpNoDelay
    override fun getInetAddress(): InetAddress? = outer.inetAddress
    override fun getPort() = outer.port
    override fun getLocalPort() = outer.localPort
    override fun toString() = "Tunnel"
}
