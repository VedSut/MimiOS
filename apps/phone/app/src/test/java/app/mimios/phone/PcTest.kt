package app.mimios.phone

import app.mimios.phone.core.*
import kotlinx.coroutines.*
import kotlinx.serialization.json.*
import org.junit.Assert.assertEquals
import org.junit.Test

class PcTest {
    /** кнопка звука меняется сразу, а сводка, посланная до просьбы, её не возвращает */
    @Test fun muteShowsAtOnce() = runBlocking {
        val loud = readState(buildJsonObject { put("mute", false) })
        val sent = mutableListOf<JsonObject>()
        Pc.post = { sent += it; true }
        Pc.seen(loud)
        fun mute() = Pc.state.value!!.mute
        suspend fun press() = async(start = CoroutineStart.UNDISPATCHED) { Pc.ask("mute", "on" to !mute()) }
        fun reply(i: Int) = Pc.answered(buildJsonObject { put("re", sent[i].long("n")); put("ok", true) })
        val a = press()
        assertEquals(true, mute())
        Pc.seen(loud); assertEquals(true, mute())
        val b = press()
        assertEquals(listOf(true, false), sent.map { it.flag("on") })
        reply(0); a.await()
        Pc.seen(loud.copy(mute = true)); assertEquals(false, mute())
        reply(1); b.await()
        // дальше решает компьютер
        Pc.seen(loud.copy(mute = true)); assertEquals(true, mute())
        Pc.lost()
    }

    /** новая схема питания сразу гасит прежнюю, выключить схему нельзя, отказ компьютера всё возвращает */
    @Test fun modesShowAtOnce() = runBlocking {
        val was = readState(buildJsonObject { putJsonArray("modes") { for ((i, on) in listOf("hard" to true, "power:a" to true, "power:b" to false)) addJsonObject { put("id", i); put("name", i); put("on", on) } } })
        val sent = mutableListOf<JsonObject>()
        Pc.post = { sent += it; true }
        Pc.seen(was)
        fun on() = Pc.state.value!!.modes.filter { it.on }.map { it.id }
        suspend fun set(id: String, v: Boolean) = async(start = CoroutineStart.UNDISPATCHED) { Pc.ask("mode", "id" to id, "on" to v) }
        val a = set("power:b", true)
        assertEquals(listOf("hard", "power:b"), on())
        val b = set("hard", false)
        Pc.seen(was); assertEquals(listOf("power:b"), on())
        val c = set("power:b", false)
        assertEquals(listOf("power:b"), on())
        for (m in sent) Pc.answered(buildJsonObject { put("re", m.long("n")); put("err", "Не получилось") })
        assertEquals(true, listOf(a, b, c).awaitAll().all { it.isFailure })
        Pc.seen(was); assertEquals(listOf("hard", "power:a"), on())
        Pc.lost()
    }
}
