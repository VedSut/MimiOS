package app.mimios.phone.core

import android.net.Uri
import android.util.Base64
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ConcurrentSkipListMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.*

enum class Status { /** компьютер ещё не подключён */ None, /** телефон не в домашней сети, а вне дома связь не включена или нет интернета */ NoNet, Searching, Away, /** компьютер отвечает, но телефон отвязан */ Unlinked, Online }

fun JsonObject.str(k: String) = (this[k] as? JsonPrimitive)?.contentOrNull ?: ""
fun JsonObject.flag(k: String) = (this[k] as? JsonPrimitive)?.booleanOrNull ?: false
fun JsonObject.num(k: String) = (this[k] as? JsonPrimitive)?.doubleOrNull
fun JsonObject.long(k: String) = num(k)?.toLong()
fun JsonObject.list(k: String) = (this[k] as? JsonArray)?.filterIsInstance<JsonObject>() ?: emptyList()

data class Song(val title: String, val artist: String, val on: Boolean, val next: Boolean, val prev: Boolean, val key: String)
data class Mode(val id: String, val name: String, val on: Boolean)
data class PcState(
    val vol: Int?, val mute: Boolean, val song: Song?, val cpu: Int?, val gpu: Int?, val temp: Int?, val mem: Long, val memAll: Long, val disk: Int?, val free: Long?, val total: Long?,
    val fps: Int?, val playing: Boolean, val game: String, val batt: Int?, val charge: Boolean, val modes: List<Mode>,
    /** разрешены ли команды; null — Mimi на компьютере о них ещё не знает */ val cmd: Boolean? = null,
)
/** команда и её вывод. ask — число, с которым её подписали */
data class Run(val ask: String, val text: String, val out: String = "", val done: Boolean = false, val code: Int = 0, val why: String = "")
data class PcApp(val id: Long, val name: String, val title: String, val wins: Int, val cpu: Int, val mem: Long, val kill: Boolean, val lock: String, val key: String)
data class PcFile(val id: Long, val name: String, val size: Long)
data class Act(val v: String, val title: String, val sign: Boolean)
/** вопрос Guard */
data class Quest(val id: Long, val ask: String, val name: String, val text: String, val exe: String, val frozen: Boolean, val acts: List<Act>) { val face get() = "$name\n$text\n$exe" }
data class Event(val at: Long, val title: String, val body: String, val guard: Boolean)
enum class Way { Up, Down }
data class Move(val id: Long, val name: String, val size: Long, val done: Long, val way: Way, val error: String? = null, val ready: Boolean = false, val uri: Uri? = null)

private const val POWER = "power:"

/** Всё, что известно о компьютере. Меняет только служба связи, экраны читают */
object Pc {
    val status = MutableStateFlow(Status.None)
    val name = MutableStateFlow("")
    val state = MutableStateFlow<PcState?>(null)
    val quests = MutableStateFlow<List<Quest>>(emptyList())
    val files = MutableStateFlow<List<PcFile>>(emptyList())
    val events = MutableStateFlow<List<Event>>(emptyList())
    val moves = MutableStateFlow<List<Move>>(emptyList())
    val cover = MutableStateFlow<kotlin.Pair<String, ByteArray>?>(null)
    /** команды с этого запуска приложения: на диск не пишутся, в них бывают пароли */
    val runs = MutableStateFlow<List<Run>>(emptyList())
    /** открыт ли экран приложения: только тогда компьютер присылает нагрузку */
    val shown = MutableStateFlow(false)

    private val next = AtomicLong(1)
    private val waits = ConcurrentHashMap<Long, CompletableDeferred<JsonObject>>()
    /** перемены, о которых попросили, а компьютер ещё не ответил: сводка, посланная до просьбы, не должна вернуть кнопку назад */
    private val hopes = ConcurrentSkipListMap<Long, (PcState) -> PcState>()
    /** послать сообщение компьютеру; ставит служба, пока связь есть */
    @Volatile var post: (suspend (JsonObject) -> Boolean)? = null

    /** просьба компьютеру. Ошибка приходит текстом для человека */
    suspend fun ask(op: String, vararg f: kotlin.Pair<String, Any?>): Result<JsonObject> {
        val send = post ?: return Result.failure(Exception("Компьютер не на связи"))
        val n = next.getAndIncrement()
        val wait = CompletableDeferred<JsonObject>().also { waits[n] = it }
        hope(op, f.toMap())?.let { h -> hopes[n] = h; state.update { it?.let(h) } }
        try {
            val m = buildJsonObject { put("op", op); put("n", n); for ((k, v) in f) when (v) { is String -> put(k, v); is Boolean -> put(k, v); is Number -> put(k, v); else -> put(k, JsonNull) } }
            if (!send(m)) return Result.failure(Exception("Компьютер не на связи"))
            val r = withTimeoutOrNull(12_000) { wait.await() } ?: return Result.failure(Exception("Компьютер не ответил"))
            return r.str("err").let { if (it.isEmpty()) Result.success(r) else Result.failure(Exception(it)) }
        } finally { waits.remove(n); hopes.remove(n) }
    }
    /** что станет на экране, не дожидаясь ответа */
    private fun hope(op: String, f: Map<String, Any?>): ((PcState) -> PcState)? {
        val on = f["on"] as? Boolean ?: return null
        val id = f["id"] as? String
        return when {
            op == "mute" -> { s -> s.copy(mute = on) }
            op != "mode" || id == null -> null
            !id.startsWith(POWER) -> { s -> s.copy(modes = s.modes.map { if (it.id == id) it.copy(on = on) else it }) }
            // схема питания всегда одна: новая гасит прежнюю, а выключить саму нельзя
            on -> { s -> s.copy(modes = s.modes.map { if (it.id.startsWith(POWER)) it.copy(on = it.id == id) else it }) }
            else -> null
        }
    }
    /** сводка с компьютера */
    fun seen(s: PcState) { state.value = hopes.values.fold(s) { a, h -> h(a) } }
    fun answered(j: JsonObject) { j.long("re")?.let { waits.remove(it)?.complete(j) } }
    /** вывод команды; длинный показываем с конца */
    fun ran(j: JsonObject) = runs.update { l -> l.map { r -> if (r.ask != j.str("id")) r else if (j.flag("done")) r.copy(done = true, code = j.num("code")?.toInt() ?: -1, why = j.str("why")) else r.copy(out = (r.out + j.str("out")).let { if (it.length > 20_000) "…" + it.takeLast(20_000) else it }) } }
    fun lost() { runs.update { l -> l.map { if (it.done) it else it.copy(done = true, why = "Связь прервалась: чем кончилось, неизвестно") } }; post = null; waits.values.forEach { it.complete(buildJsonObject { put("err", "Связь прервалась") }) }; waits.clear(); state.value = null }

    fun move(m: Move) = moves.update { l -> if (l.any { it.id == m.id }) l.map { if (it.id == m.id) m else it } else (listOf(m) + l).take(30) }
    fun newMove() = next.getAndIncrement()
}

fun readState(j: JsonObject): PcState = PcState(
    j.num("vol")?.toInt()?.coerceIn(0, 100), j.flag("mute"),
    (j["media"] as? JsonObject)?.let { Song(it.str("title"), it.str("artist"), it.flag("on"), it.flag("next"), it.flag("prev"), it.str("key")) },
    j.num("cpu")?.toInt(), j.num("gpu")?.toInt(), j.num("temp")?.toInt(), j.long("mem") ?: 0, j.long("memAll") ?: 0, j.num("disk")?.toInt(), j.long("free"), j.long("total"),
    j.num("fps")?.toInt(), j.flag("playing"), j.str("game"), j.num("batt")?.toInt(), j.flag("charge"), j.list("modes").map { Mode(it.str("id"), it.str("name"), it.flag("on")) },
    (j["cmd"] as? JsonPrimitive)?.booleanOrNull,
)
fun readApps(j: JsonObject) = j.list("list").mapNotNull { a -> PcApp(a.long("id") ?: return@mapNotNull null, a.str("name"), a.str("title"), a.num("wins")?.toInt() ?: 1, a.num("cpu")?.toInt() ?: 0, a.long("mem") ?: 0, a.flag("kill"), a.str("lock"), a.str("key")) }
fun readFiles(j: JsonObject) = j.list("list").mapNotNull { f -> PcFile(f.long("id") ?: return@mapNotNull null, f.str("name"), f.long("size") ?: 0) }
fun readQuests(j: JsonObject) = j.list("list").mapNotNull { q -> Quest(q.long("id") ?: return@mapNotNull null, q.str("ask"), q.str("name"), q.str("text"), q.str("exe"), q.flag("frozen"), q.list("acts").map { Act(it.str("v"), it.str("t"), it.flag("sign")) }) }
fun picture(s: String): ByteArray? = if (s.isEmpty()) null else runCatching { Base64.decode(s, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP) }.getOrNull()
