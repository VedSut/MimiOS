package app.mimios.phone.net

import java.io.Closeable
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.math.BigInteger
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject

/** Рукопожатие и сообщения: шифр, ключи и сеть. Что и в каком порядке лежит в байтах, знает Core, общий с компьютером. Описание — PROTOCOL.md */

const val HELLO = 151
const val PORT = 47115

fun ascii(s: String) = s.toByteArray(Charsets.US_ASCII)
fun random(n: Int) = ByteArray(n).also { SecureRandom().nextBytes(it) }
fun b64(b: ByteArray): String = Base64.getUrlEncoder().withoutPadding().encodeToString(b)
fun unb64(s: String): ByteArray? = runCatching { Base64.getUrlDecoder().decode(s) }.getOrNull()

/** Подпись сообщений ключом телефона. Сам ключ лежит в хранилище Android и наружу не выдаётся */
fun interface Sealer { fun mac(b: ByteArray): ByteArray }
class SoftKey(private val k: ByteArray) : Sealer { override fun mac(b: ByteArray) = Core.hmac(k, b) }

// ---------------------------------------------------------------- ключи на одно соединение

private val curve: ECParameterSpec by lazy { AlgorithmParameters.getInstance("EC").run { init(ECGenParameterSpec("secp256r1")); getParameterSpec(ECParameterSpec::class.java) } }

fun pack(p: ECPoint): ByteArray {
    fun side(v: BigInteger) = v.toByteArray().let { b -> ByteArray(32).also { o -> val n = minOf(b.size, 32); b.copyInto(o, 32 - n, b.size - n) } }
    return byteArrayOf(4) + side(p.affineX) + side(p.affineY)
}

/** точка обязана лежать на кривой: иначе по ответам можно узнать закрытый ключ */
fun unpack(b: ByteArray): ECPublicKey? {
    if (b.size != 65 || b[0] != 4.toByte()) return null
    val (x, y) = BigInteger(1, b.copyOfRange(1, 33)) to BigInteger(1, b.copyOfRange(33, 65))
    val p = (curve.curve.field as java.security.spec.ECFieldFp).p
    if (x >= p || y >= p || (y * y - (x * x * x + curve.curve.a * x + curve.curve.b)).mod(p).signum() != 0) return null
    return runCatching { KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(ECPoint(x, y), curve)) as ECPublicKey }.getOrNull()
}

class Pair(private val secret: PrivateKey, val open: ByteArray) {
    fun agree(peer: ByteArray): ByteArray? {
        val k = unpack(peer) ?: return null
        return runCatching { KeyAgreement.getInstance("ECDH").run { init(secret); doPhase(k, true); generateSecret() } }.getOrNull()
    }
    companion object {
        fun new(): Pair = KeyPairGenerator.getInstance("EC").run { initialize(ECGenParameterSpec("secp256r1")); generateKeyPair() }.let { Pair(it.private, pack((it.public as ECPublicKey).w)) }
    }
}

class Session(val c2s: ByteArray, val s2c: ByteArray, val finS: ByteArray, val finC: ByteArray, val code: String)

fun helloHead(pairing: Boolean, id: ByteArray, nonce: ByteArray, open: ByteArray) = Core.helloHead(pairing, id, nonce, open)
fun hello(k: Sealer, head: ByteArray) = head + Core.helloMac(k, head)
fun derive(k: Sealer, hello: ByteArray, ns: ByteArray, es: ByteArray, x: ByteArray): Session {
    val b = Core.derive(k, hello, ns, es, x)
    fun key(i: Int) = b.copyOfRange(i * 32, i * 32 + 32)
    return Session(key(0), key(1), key(2), key(3), String(b, 128, b.size - 128, Charsets.US_ASCII))
}
fun pairKey(secret: ByteArray) = Core.pairKey(secret)

/** AES-256-GCM. Номер сообщения не передаётся: повтор, пропуск и перестановка не расшифруются */
class Stream(key: ByteArray) {
    private val k = SecretKeySpec(key, "AES")
    private var n = 0L
    private fun cipher(mode: Int) = Cipher.getInstance("AES/GCM/NoPadding").apply { init(mode, k, GCMParameterSpec(128, Core.iv(n++))) }
    fun seal(kind: Int, b: ByteArray, len: Int = b.size): ByteArray {
        val head = Core.frame(len) ?: throw IOException("Слишком большое сообщение")
        val c = cipher(Cipher.ENCRYPT_MODE)
        val out = ByteBuffer.allocate(4 + 1 + len + 16).put(head)
        c.updateAAD(head)
        val a = c.update(byteArrayOf(kind.toByte())) ?: ByteArray(0)
        out.put(a).put(c.doFinal(b, 0, len))
        return out.array()
    }
    fun open(len: ByteArray, b: ByteArray): ByteArray = cipher(Cipher.DECRYPT_MODE).run { updateAAD(len); doFinal(b) }
}

// ---------------------------------------------------------------- соединение

class Refused(val unknown: Boolean, why: String) : IOException(why)
sealed interface Msg { class Words(val j: JsonObject) : Msg; class Data(val b: ByteArray, val from: Int) : Msg }

class Link(private val s: Socket, keys: Session) : Closeable {
    private val rx = Stream(keys.s2c)
    private val tx = Stream(keys.c2s)
    private val input = s.getInputStream()
    private val output = s.getOutputStream()

    @Synchronized fun send(j: JsonObject) { output.write(tx.seal(1, j.toString().toByteArray())) }
    @Synchronized fun data(b: ByteArray, len: Int) { output.write(tx.seal(2, b, len)) }

    /** ждать начала сообщения quiet миллисекунд (0 — сколько угодно). Любая ошибка — соединение кончилось */
    fun next(quiet: Int): Msg {
        val len = ByteArray(4)
        s.soTimeout = quiet
        input.full(len, 0, 1)
        s.soTimeout = 20_000
        input.full(len, 1, 3)
        val n = Core.size(len)
        if (n < 0) throw IOException("Чужое сообщение")
        val b = ByteArray(n).also { input.full(it, 0, n) }
        val p = try { rx.open(len, b) } catch (e: java.security.GeneralSecurityException) { throw IOException("Чужое сообщение", e) }
        return when (p[0].toInt()) {
            1 -> Msg.Words(try { Json.parseToJsonElement(String(p, 1, p.size - 1)) as JsonObject } catch (e: Exception) { throw IOException("Чужое сообщение", e) })
            2 -> Msg.Data(p, 1)
            else -> throw IOException("Чужое сообщение")
        }
    }
    fun words(quiet: Int = 10_000): JsonObject = (next(quiet) as? Msg.Words)?.j ?: throw IOException("Чужое сообщение")
    override fun close() { runCatching { s.close() } }
}

fun InputStream.full(b: ByteArray, off: Int, len: Int) { var at = 0; while (at < len) { val n = read(b, off + at, len - at); if (n < 0) throw EOFException(); at += n } }

/** подключиться и проверить, что на той стороне свой компьютер. Второе значение — число для сверки */
fun dial(s: Socket, to: InetSocketAddress, pairing: Boolean, id: ByteArray, k: Sealer): kotlin.Pair<Link, String> {
    try {
        s.tcpNoDelay = true
        s.keepAlive = true
        // шифр готовим заранее: на всё знакомство компьютер даёт пять секунд
        val me = Pair.new()
        val h = hello(k, helloHead(pairing, id, random(32), me.open))
        s.connect(to, 2500)
        s.soTimeout = 6000
        s.getOutputStream().write(h)
        val r = ByteArray(130)
        s.getInputStream().full(r, 0, 1)
        if (r[0] != 0.toByte()) throw Refused(r[0] == 1.toByte(), "Компьютер не узнаёт этот телефон")
        s.getInputStream().full(r, 1, 129)
        val (ns, es) = r.copyOfRange(1, 33) to r.copyOfRange(33, 98)
        val keys = derive(k, h, ns, es, me.agree(es) ?: throw IOException("Чужой компьютер"))
        if (!MessageDigest.isEqual(keys.finS, r.copyOfRange(98, 130))) throw IOException("Чужой компьютер")
        s.getOutputStream().write(keys.finC)
        return Link(s, keys) to keys.code
    } catch (e: Throwable) { runCatching { s.close() }; throw e }
}

// ---------------------------------------------------------------- код с экрана и поиск компьютера

class Ticket(val host: String, val port: Int, val id: ByteArray, val secret: ByteArray)

fun ticket(text: String): Ticket? {
    val b = Core.ticket(text.toByteArray()) ?: return null
    return Ticket(String(b, 34, b.size - 34, Charsets.US_ASCII), ByteBuffer.wrap(b).short.toInt() and 0xFFFF, b.copyOfRange(2, 18), b.copyOfRange(18, 34))
}

fun ask(k: Sealer, nonce: ByteArray) = Core.ask(k, nonce)
/** порт из ответа, если ответил свой компьютер */
fun here(k: Sealer, nonce: ByteArray, b: ByteArray): Int? = Core.here(k, nonce, b).takeIf { it >= 0 }

// ---------------------------------------------------------------- «Разрешить» в Guard

fun allowData(ask: ByteArray, v: String, face: String) = Core.allowData(ask, v.toByteArray(), face.toByteArray())

/** команда компьютеру */
fun cmdData(ask: ByteArray, text: String) = Core.cmdData(ask, text.toByteArray())

/** подпись из хранилища Android приходит в DER, компьютер ждёт 64 байта подряд */
fun rawSign(der: ByteArray): ByteArray? = Core.rawSign(der)
