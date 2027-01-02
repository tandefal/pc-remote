package dev.pcremote.app.data

data class ComputerCredentials(val id: String, val name: String, val host: String, val port: Int, val token: String, val certificateSha256: String, val fixedAddress: Boolean = false, val relay: Relay? = null)
data class DiscoveredComputer(val id: String, val name: String, val host: String, val port: Int, val certificateSha256: String, val relay: Relay? = null)
/** Сервер-посредник для связи вне дома. Его адрес и ключ телефону сообщает сам компьютер. */
data class Relay(val url: String, val key: String)
/** Все процессы одной программы: проценты процессора и видеокарты, память в байтах, чтение и запись в байтах за секунду. */
data class ProgramUsage(val name: String, val file: String, val count: Int, val cpu: Double, val memory: Double, val gpu: Double, val io: Double)
data class RemoteApp(val id: String, val name: String, val iconPngBase64: String?, val windowCount: Int)
data class PairingPayload(val id: String, val name: String, val port: Int, val secret: String, val certificateSha256: String)
