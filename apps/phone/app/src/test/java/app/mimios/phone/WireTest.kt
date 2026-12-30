package app.mimios.phone

import app.mimios.phone.net.*
import java.io.File
import java.math.BigInteger
import java.net.InetSocketAddress
import java.net.Socket
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Те же примеры сверяет link/wire.rs на компьютере, а посчитал их tools/vectors.mjs */
class WireTest {
    private val v = File(System.getProperty("mimi.vectors")!!).readLines().associate { it.substringBefore('=') to it.substringAfter('=').chunked(2).map { h -> h.toInt(16).toByte() }.toByteArray() }
    private fun g(k: String) = v.getValue(k)
    private fun side(secret: ByteArray, open: ByteArray): Pair {
        val c = AlgorithmParameters.getInstance("EC").run { init(ECGenParameterSpec("secp256r1")); getParameterSpec(ECParameterSpec::class.java) }
        return Pair(KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(BigInteger(1, secret), c)), open)
    }

    @Test fun sameAsEverywhere() {
        val k = SoftKey(g("key"))
        assertArrayEquals(g("pair_key"), pairKey(g("secret")))
        val c = side(g("client_secret"), g("client_open"))
        assertArrayEquals(g("shared"), c.agree(g("server_open")))
        assertArrayEquals(g("hello"), hello(k, helloHead(false, g("id"), g("client_nonce"), c.open)))
        assertEquals(HELLO, g("hello").size)
        val s = derive(k, g("hello"), g("server_nonce"), g("server_open"), g("shared"))
        for ((n, b) in listOf("c2s" to s.c2s, "s2c" to s.s2c, "fin_s" to s.finS, "fin_c" to s.finC)) assertArrayEquals(n, g(n), b)
        assertEquals(String(g("code")), s.code)
        val tx = Stream(s.c2s)
        for (n in listOf("frame0", "frame1")) assertArrayEquals(n, g(n), tx.seal(1, g("text")))
        val nonce = g("ask").copyOfRange(4, 36)
        assertArrayEquals(g("ask"), ask(k, nonce))
        assertEquals(47115, here(k, nonce, g("here")))
        assertNull(here(SoftKey(g("shared")), nonce, g("here")))
        assertEquals(b64(g("room")), room(k))
        assertArrayEquals(g("cmd_data"), cmdData(g("allow_ask"), String(g("cmd_text"))))
        assertArrayEquals(g("sign_data"), allowData(g("allow_ask"), "allow", String(g("allow_face"))))
        for (d in listOf("sign_der")) assertEquals(64, rawSign(g(d))!!.size)
        val sg = java.security.Signature.getInstance("SHA256withECDSA").run { initVerify(unpack(g("sign_open"))); update(g("sign_data")); verify(g("sign_der")) }
        assertTrue(sg)
        assertNull(rawSign(byteArrayOf(1, 2, 3)))
    }

    @Test fun repeatsAndJunk() {
        val key = random(32)
        val (a, b) = Stream(key) to Stream(key)
        val m = a.seal(1, ascii("one"))
        fun open(s: Stream, m: ByteArray) = runCatching { s.open(m.copyOf(4), m.copyOfRange(4, m.size)) }
        assertTrue(open(b, m).isSuccess)
        assertTrue(open(b, m).isFailure)
        assertTrue(open(Stream(key), a.seal(1, ascii("two"))).isFailure)
        assertNull(unpack(ByteArray(65)))
        assertNull(unpack(Pair.new().open.also { it[50] = (it[50] + 1).toByte() }))
    }

    /** граница с Rust: массив не той длины — обрыв связи, а отказ хранилища ключей доходит таким, какой был */
    @Test fun errorsCrossTheBorder() {
        val k = SoftKey(ByteArray(32))
        fun why(f: () -> Unit) = runCatching(f).exceptionOrNull()
        assertTrue(why { Core.size(ByteArray(3)) } is java.io.IOException)
        assertTrue(why { derive(k, ByteArray(HELLO), ByteArray(31), ByteArray(65), ByteArray(32)) } is java.io.IOException)
        assertTrue(why { Stream(ByteArray(32)).seal(2, ByteArray(0), 256 * 1024 + 1) } is java.io.IOException)
        val broken = java.security.InvalidKeyException("ключ пропал")
        for (f in listOf<(Sealer) -> Any?>({ room(it) }, { ask(it, ByteArray(32)) }, { here(it, ByteArray(32), ascii("MIM!") + ByteArray(34)) }, { hello(it, ByteArray(119)) })) assertSame(broken, why { f { throw broken } })
        // короткая метка вместо 32 байт
        assertTrue(why { room { ByteArray(5) } } != null)
        assertNull(rawSign(ByteArray(0)))
        assertEquals(-1, Core.size(ByteArray(4)))
    }

    @Test fun tickets() {
        val (id, s) = b64(ByteArray(16)) to b64(ByteArray(16) { 1 })
        assertEquals(47115, ticket("MIMI1/192.168.1.20:47115/$id/$s")!!.port)
        for (t in listOf("", "https://github.com", "MIMI1/8.8.8.8:47115/$id/$s", "MIMI1/192.168.1.300:47115/$id/$s", "MIMI1/192.168.1.2:0/$id/$s", "MIMI1/192.168.1.2:47115/$id/", "MIMI2/192.168.1.2:47115/$id/$s", "MIMI1/evil.com:47115/$id/$s")) assertNull(t, ticket(t))
        assertNotNull(ticket("MIMI1/100.80.0.1:1/$id/$s"))
        assertNull(ticket("MIMI1/100.128.0.1:1/$id/$s"))
    }

    /** то же через посредника: MIMI_EXE и MIMI_RELAY */
    @Test(timeout = 90_000) fun throughTheRelay() {
        val (exe, base) = System.getenv("MIMI_EXE") to System.getenv("MIMI_RELAY")
        assumeTrue(exe != null && base != null)
        val dir = File(System.getProperty("java.io.tmpdir"), "mimi_far_${System.nanoTime()}")
        val p = ProcessBuilder(exe, "--phone-link").start()
        try {
            val (out, inp) = p.outputStream.bufferedWriter() to p.inputStream.bufferedReader()
            fun tell(j: JsonObject) { out.write(j.toString()); out.newLine(); out.flush() }
            fun wait(k: String): JsonObject { while (true) { val j = Json.parseToJsonElement(inp.readLine()) as JsonObject; if (k in j) return j } }
            tell(buildJsonObject { put("bind", "127.0.0.1"); put("port", 47935); put("pc", "Проверка"); put("dir", dir.path); put("relay", base) })
            wait("up")
            val (id, key) = random(16) to random(32)
            val k = SoftKey(key)
            fun far(k2: Sealer = k) = dial(Far(room(k), base!!), InetSocketAddress(0), false, id, k2).first
            tell(buildJsonObject { put("do", "phones"); putJsonArray("list") { addJsonObject { put("id", b64(id)); put("name", "Телефон"); put("key", b64(key)) } } })
            assertTrue("выключено", runCatching { far() }.isFailure)
            tell(buildJsonObject { put("do", "far"); put("on", true) })
            var l: Link? = null
            for (i in 0 until 40) { l = runCatching { far() }.getOrNull(); if (l != null) break; Thread.sleep(250) }
            l!!.send(buildJsonObject { put("op", "hi") })
            assertTrue(l.words().getValue("far").jsonPrimitive.boolean)
            assertEquals("files", l.words().getValue("ev").jsonPrimitive.content)
            assertTrue("чужой ключ", runCatching { far(SoftKey(random(32))) }.isFailure)
            // молчание — срок ожидания, а не обрыв
            assertTrue(runCatching { l.words(300) }.exceptionOrNull() is java.net.SocketTimeoutException)
            l.send(buildJsonObject { put("op", "ping"); put("n", 5) })
            assertEquals(5, l.words().getValue("re").jsonPrimitive.int)
            // файл больше окна в обе стороны
            val body = ByteArray(9_000_001) { (it * 31 shr 3).toByte() }
            far().use { u ->
                u.send(buildJsonObject { put("op", "put"); put("name", "проба.bin"); put("size", body.size) })
                assertTrue("ok" in u.words())
                for (i in body.indices step 131072) { val c = body.copyOfRange(i, minOf(i + 131072, body.size)); u.data(c, c.size) }
                assertTrue("done" in u.words(30_000))
            }
            val f = File(wait("got").getValue("got").jsonPrimitive.content)
            assertArrayEquals(body, f.readBytes())
            tell(buildJsonObject { put("do", "offer"); putJsonArray("paths") { add(f.path) } })
            val n = l.words().getValue("list").jsonArray[0].jsonObject.getValue("id")
            far().use { d ->
                d.send(buildJsonObject { put("op", "get"); put("id", n) })
                assertEquals(body.size, d.words().getValue("size").jsonPrimitive.int)
                // телефон задумался: компьютер ждёт подтверждений, данные не теряются
                Thread.sleep(1500)
                val got = java.io.ByteArrayOutputStream()
                while (got.size() < body.size) (d.next(10_000) as Msg.Data).let { got.write(it.b, it.from, it.b.size - it.from) }
                assertArrayEquals(body, got.toByteArray())
                d.send(buildJsonObject { put("op", "saved") })
            }
            wait("gave")
            tell(buildJsonObject { put("do", "phones"); putJsonArray("list") {} })
            assertEquals("unlinked", l.words().getValue("ev").jsonPrimitive.content)
            assertTrue(runCatching { l.words() }.isFailure)
        } finally { p.outputStream.close(); if (!p.waitFor(3, java.util.concurrent.TimeUnit.SECONDS)) p.destroyForcibly(); dir.deleteRecursively() }
    }

    /** настоящий сервер: MIMI_EXE — путь к Mimi.exe. Слушает только 127.0.0.1 */
    @Test(timeout = 90_000) fun realServer() {
        val exe = System.getenv("MIMI_EXE")
        assumeTrue(exe != null)
        val dir = File(System.getProperty("java.io.tmpdir"), "mimi_kt_${System.nanoTime()}")
        val p = ProcessBuilder(exe, "--phone-link").redirectErrorStream(false).start()
        try {
            val (out, inp) = p.outputStream.bufferedWriter() to p.inputStream.bufferedReader()
            fun tell(j: JsonObject) { out.write(j.toString()); out.newLine(); out.flush() }
            fun wait(k: String): JsonObject { while (true) { val j = Json.parseToJsonElement(inp.readLine()) as JsonObject; if (k in j) return j } }
            tell(buildJsonObject { put("bind", "127.0.0.1"); put("port", 47925); put("pc", "Проверка"); put("dir", dir.path) })
            val at = InetSocketAddress("127.0.0.1", wait("up").getValue("up").jsonPrimitive.int)
            // подключение по коду
            val (cid, secret) = random(16) to random(16)
            tell(buildJsonObject { put("do", "code"); put("id", b64(cid)); put("secret", b64(secret)) })
            Thread.sleep(200)
            val (pl, code) = dial(Socket(), at, true, cid, SoftKey(pairKey(secret)))
            pl.send(buildJsonObject { put("op", "pair"); put("name", "Телефон") })
            val q = wait("pair")
            assertEquals(code, q.getValue("code").jsonPrimitive.content)
            val (id, key) = random(16) to random(32)
            tell(buildJsonObject { put("do", "phones"); putJsonArray("list") { addJsonObject { put("id", b64(id)); put("name", "Телефон"); put("key", b64(key)) } } })
            tell(buildJsonObject { put("do", "paired"); put("wait", q.getValue("pair")); putJsonObject("msg") { put("id", b64(id)); put("key", b64(key)) } })
            assertEquals(b64(key), pl.words().getValue("key").jsonPrimitive.content)
            // работа
            val k = SoftKey(key)
            val l = dial(Socket(), at, false, id, k).first
            l.send(buildJsonObject { put("op", "hi") })
            assertEquals("Проверка", l.words().getValue("pc").jsonPrimitive.content)
            assertEquals("files", l.words().getValue("ev").jsonPrimitive.content)
            l.send(buildJsonObject { put("op", "vol"); put("v", 30); put("n", 5) })
            assertEquals(b64(id), wait("ask").getValue("from").jsonPrimitive.content)
            tell(buildJsonObject { put("do", "send"); put("to", b64(id)); putJsonObject("msg") { put("re", 5); put("ok", true) } })
            assertEquals(5, l.words().getValue("re").jsonPrimitive.int)
            // файл туда и обратно, больше одного сообщения
            val body = ByteArray(600_001) { (it * 31 shr 3).toByte() }
            val u = dial(Socket(), at, false, id, k).first
            u.send(buildJsonObject { put("op", "put"); put("name", "проба.bin"); put("size", body.size) })
            assertTrue("ok" in u.words())
            for (i in body.indices step 131072) { val c = body.copyOfRange(i, minOf(i + 131072, body.size)); u.data(c, c.size) }
            assertTrue("done" in u.words())
            val f = File(wait("got").getValue("got").jsonPrimitive.content)
            assertArrayEquals(body, f.readBytes())
            tell(buildJsonObject { put("do", "offer"); putJsonArray("paths") { add(f.path) } })
            val n = l.words().getValue("list").jsonArray[0].jsonObject.getValue("id")
            val d = dial(Socket(), at, false, id, k).first
            d.send(buildJsonObject { put("op", "get"); put("id", n) })
            assertEquals(body.size, d.words().getValue("size").jsonPrimitive.int)
            var got = ByteArray(0)
            while (got.size < body.size) (d.next(5000) as Msg.Data).let { got += it.b.copyOfRange(it.from, it.b.size) }
            assertArrayEquals(body, got)
            d.send(buildJsonObject { put("op", "saved") })
            // чужой ключ и отвязанный телефон
            assertTrue(runCatching { dial(Socket(), at, false, id, SoftKey(random(32))) }.isFailure)
            tell(buildJsonObject { put("do", "phones"); putJsonArray("list") {} })
            assertEquals("unlinked", l.words().getValue("ev").jsonPrimitive.content)
            assertTrue((runCatching { dial(Socket(), at, false, id, k) }.exceptionOrNull() as Refused).unknown)
        } finally { p.outputStream.close(); if (!p.waitFor(3, java.util.concurrent.TimeUnit.SECONDS)) { p.destroyForcibly(); fail("Сервер не закрылся вместе с каналом") }; dir.deleteRecursively() }
    }
}
