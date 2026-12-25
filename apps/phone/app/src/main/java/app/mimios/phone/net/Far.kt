package app.mimios.phone.net

import java.io.DataInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketTimeoutException
import java.net.URI
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.util.Base64
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

const val RELAY = "https://mimi-relay.soundclaude-app.workers.dev"
/** столько отправленного может оставаться без подтверждения; то же число в link/far.rs */
private const val WINDOW = 2L shl 20
private const val ACK = 256 * 1024
private const val FRAME = 512 * 1024

/** имя комнаты у посредника: его знают только этот телефон и этот компьютер, а ключ по нему не найти */
fun room(k: Sealer): String = b64(k.mac(ascii("mimi relay 1")))

/**
 * Соединение с компьютером вне дома, через посредника (apps/relay). Снаружи обычный Socket, поэтому рукопожатие и шифр из Wire.kt
 * идут внутри без изменений: посредник видит только их. Описание — PROTOCOL.md, раздел «Вне дома»
 */
class Far(private val room: String, base: String = RELAY) : Socket() {
    private val at = URI(base)
    @Volatile private var raw = Socket()
    private lateinit var input: DataInputStream
    private lateinit var output: OutputStream

    private val lock = Object()
    private val queue = ArrayDeque<ByteArray>()
    private var queued = 0L
    private var from = 0
    private var got = 0L
    private var told = 0L
    private var sent = 0L
    private var acked = 0L
    private var go = false
    private var over = false
    @Volatile private var wait = 0
    private var ear: Thread? = null

    /** адрес компьютера здесь не нужен: посредник сам знает, кого звать */
    override fun connect(to: SocketAddress?, timeout: Int) {
        val tls = at.scheme == "https"
        val port = if (at.port > 0) at.port else if (tls) 443 else 80
        raw.tcpNoDelay = true
        raw.keepAlive = true
        raw.connect(InetSocketAddress(at.host, port), 8000)
        raw.soTimeout = 8000
        if (tls) raw = ((SSLSocketFactory.getDefault() as SSLSocketFactory).createSocket(raw, at.host, port, true) as SSLSocket).apply {
            // без этого Java проверила бы сертификат, но не имя в нём
            sslParameters = sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
            startHandshake()
        }
        input = DataInputStream(raw.getInputStream().buffered(64 * 1024))
        output = raw.getOutputStream()
        val key = Base64.getEncoder().encodeToString(random(16))
        output.write(ascii("GET /1/phone HTTP/1.1\r\nHost: ${at.rawAuthority}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: $key\r\nX-Mimi-Room: $room\r\n\r\n"))
        val head = StringBuilder()
        // срок на весь ответ: по байту в несколько секунд он тянулся бы часами
        val late = System.nanoTime() + 10_000_000_000
        while (!head.endsWith("\r\n\r\n")) { val c = input.read(); if (c < 0 || head.length > 8192 || System.nanoTime() > late) throw IOException("Посредник не ответил"); head.append(c.toChar()) }
        val lines = head.split("\r\n")
        // 404 — компьютер не на связи
        if (lines[0].split(' ').getOrNull(1) != "101") throw IOException("Компьютер не на связи")
        val good = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-1").digest(ascii(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")))
        if (lines.none { it.substringBefore(':').equals("Sec-WebSocket-Accept", true) && it.substringAfter(':').trim() == good }) throw IOException("Посредник не ответил")
        raw.soTimeout = 0
        ear = Thread(::listen, "mimi-far").apply { isDaemon = true; start() }
        synchronized(lock) {
            val end = System.nanoTime() + 8_000_000_000
            while (!go && !over) { val left = (end - System.nanoTime()) / 1_000_000; if (left <= 0) break; lock.wait(left) }
            if (!go || over) throw IOException("Компьютер не на связи")
        }
    }

    private fun listen() {
        try {
            while (true) {
                val (a, b) = input.readUnsignedByte() to input.readUnsignedByte()
                val n = when (val n = b and 127) { 126 -> input.readUnsignedShort().toLong(); 127 -> input.readLong(); else -> n.toLong() }
                // сервер маску не ставит; длину проверяем до того, как просить память
                if (b and 128 != 0 || n !in 0..FRAME) break
                val d = ByteArray(n.toInt()).also { input.readFully(it) }
                when (a and 15) {
                    0, 2 -> if (n > 0) synchronized(lock) { queue.addLast(d); queued += d.size; lock.notifyAll(); if (queued > WINDOW + FRAME) throw IOException() }
                    1 -> { val t = String(d, Charsets.US_ASCII); synchronized(lock) { if (t == "go") go = true else { val k = t.removePrefix("a").toLong(); if (k > sent) throw IOException(); acked = maxOf(acked, k) }; lock.notifyAll() } }
                    9 -> frame(10, d, 0, d.size)
                    10 -> {}
                    else -> break
                }
            }
        } catch (_: Exception) {
        } finally { synchronized(lock) { over = true; lock.notifyAll() }; runCatching { raw.close() } }
    }

    private fun frame(op: Int, b: ByteArray, off: Int, len: Int) {
        val mask = random(4)
        val f = ByteBuffer.allocate(14 + len).put((128 or op).toByte())
        when { len < 126 -> f.put((128 or len).toByte()); len < 65536 -> f.put((128 or 126).toByte()).putShort(len.toShort()); else -> f.put((128 or 127).toByte()).putLong(len.toLong()) }
        f.put(mask)
        val (o, p) = f.array() to f.position()
        for (i in 0 until len) o[p + i] = (b[off + i].toInt() xor mask[i and 3].toInt()).toByte()
        synchronized(output) { output.write(o, 0, p + len) }
    }

    override fun getInputStream(): InputStream = object : InputStream() {
        override fun read(): Int { val b = ByteArray(1); return if (read(b, 0, 1) < 0) -1 else b[0].toInt() and 255 }
        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (len == 0) return 0
            var tell = 0L
            val n = synchronized(lock) {
                val end = System.nanoTime() + wait * 1_000_000L
                while (queue.isEmpty()) {
                    if (over) return -1
                    if (wait == 0) { lock.wait(); continue }
                    val left = (end - System.nanoTime()) / 1_000_000
                    if (left <= 0) throw SocketTimeoutException()
                    lock.wait(left)
                }
                val d = queue.first()
                val n = minOf(len, d.size - from)
                d.copyInto(b, off, from, from + n)
                from += n
                if (from == d.size) { queue.removeFirst(); from = 0 }
                queued -= n; got += n
                if (got - told >= ACK) { told = got; tell = got }
                n
            }
            // подтверждаем прочитанное: дальше компьютер шлёт только после этого
            if (tell > 0) ascii("a$tell").let { frame(1, it, 0, it.size) }
            return n
        }
    }
    override fun getOutputStream(): OutputStream = object : OutputStream() {
        override fun write(b: Int) = write(byteArrayOf(b.toByte()), 0, 1)
        override fun write(b: ByteArray, off: Int, len: Int) {
            var at = off
            while (at < off + len) {
                val n = minOf(off + len - at, 128 * 1024)
                synchronized(lock) {
                    val end = System.nanoTime() + 30_000_000_000
                    while (!over && sent + n > acked + WINDOW) { val left = (end - System.nanoTime()) / 1_000_000; if (left <= 0) throw SocketTimeoutException(); lock.wait(left) }
                    if (over) throw IOException("Связь прервалась")
                    sent += n
                }
                frame(2, b, at, n)
                at += n
            }
        }
    }
    override fun setSoTimeout(ms: Int) { wait = ms }
    override fun setTcpNoDelay(on: Boolean) {}
    override fun setKeepAlive(on: Boolean) {}
    /** сначала попрощаться: если просто оборвать, последнее сообщение иногда не доходит. Вызывают и из потока экрана, поэтому ждёт отдельный поток */
    override fun close() {
        val first = synchronized(lock) { !over.also { over = true; lock.notifyAll() } }
        val e = ear
        if (e == null) runCatching { raw.close() }
        else if (first) Thread({
            Thread({ runCatching { frame(8, byteArrayOf(3, 0xE8.toByte()), 0, 2) } }, "mimi-bye").apply { isDaemon = true }.start()
            e.join(3000)
            runCatching { raw.close() }
        }, "mimi-far-end").apply { isDaemon = true }.start()
        super.close()
    }
}
