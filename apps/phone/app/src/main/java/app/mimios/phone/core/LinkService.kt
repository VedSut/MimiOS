package app.mimios.phone.core

import android.app.Service
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.provider.Settings
import app.mimios.phone.App
import app.mimios.phone.net.*
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.serialization.json.*

/** Держит связь с компьютером. Тихое постоянное уведомление — условие Android: без него приложение в фоне усыпят */
class LinkService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val kick = Channel<Unit>(Channel.CONFLATED)
    private val nets = ConcurrentHashMap<Network, NetworkCapabilities>()
    private val store by lazy { (application as App).store }
    @Volatile private var live: Link? = null
    /** сеть, через которую Android выходит в интернет, и та, через которую связь идёт сейчас, если она идёт через посредника */
    @Volatile private var web: Network? = null
    @Volatile private var via: Network? = null

    private val watcher = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(n: Network, c: NetworkCapabilities) { if (nets.put(n, c) == null) { again(); kick.trySend(Unit) } }
        override fun onLost(n: Network) { nets.remove(n); kick.trySend(Unit) }
    }
    private val online = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(n: Network) { web = n; if (via != null && via != n) again(); kick.trySend(Unit) }
        override fun onLost(n: Network) { if (web == n) web = null; kick.trySend(Unit) }
    }
    /** связь через посредника начать заново: может быть, теперь компьютер виден и напрямую */
    private fun again() { if (via != null) live?.close() }
    private val screen = object : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) { kick.trySend(Unit) } }

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        // домашняя сеть, провод или VPN до дома. Мобильная сеть сюда не входит: напрямую через неё компьютер не виден
        val r = NetworkRequest.Builder().removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN).addTransportType(NetworkCapabilities.TRANSPORT_WIFI).addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET).addTransportType(NetworkCapabilities.TRANSPORT_VPN).build()
        getSystemService(ConnectivityManager::class.java).registerNetworkCallback(r, watcher)
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(online)
        registerReceiver(screen, IntentFilter(Intent.ACTION_SCREEN_ON))
        scope.launch { run() }
        scope.launch { Pc.status.collectLatest { Notes.ongoing(this@LinkService, it) } }
        // нагрузку компьютер присылает, только пока на неё смотрят
        scope.launch {
            combine(Pc.shown, Pc.status) { a, b -> a to b }.collectLatest { (on, st) ->
                if (st != Status.Online) return@collectLatest
                if (!on) { Pc.ask("watch", "on" to false); return@collectLatest }
                while (true) { Pc.ask("watch", "on" to true).onSuccess { Pc.seen(readState(it)) }; delay(12_000) }
            }
        }
        scope.launch { Pc.state.collectLatest { s -> val k = s?.song?.key.orEmpty(); if (k.isNotEmpty() && Pc.cover.value?.first != k) Pc.ask("cover", "key" to k).onSuccess { picture(it.str("png"))?.let { p -> Pc.cover.value = k to p } } } }
    }

    override fun onStartCommand(i: Intent?, flags: Int, id: Int): Int {
        startForeground(Notes.LINK, Notes.link(this, Pc.status.value), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        if (store.pc == null) { stopSelf(); return START_NOT_STICKY }
        when (i?.action) {
            SEND -> i.clipData?.let { c -> for (n in 0 until c.itemCount) c.getItemAt(n).uri?.let { u -> scope.launch { put(u) } } }
            GET -> { val f = PcFile(i.getLongExtra("id", 0), i.getStringExtra("name") ?: "", i.getLongExtra("size", 0)); scope.launch { fetch(f) } }
            else -> kick.trySend(Unit)
        }
        return START_STICKY
    }

    override fun onDestroy() {
        for (w in listOf(watcher, online)) runCatching { getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(w) }
        runCatching { unregisterReceiver(screen) }
        live?.close()
        scope.cancel()
        Pc.lost()
        super.onDestroy()
    }

    // -------------------------------------------------------------- связь

    private suspend fun run() {
        var (bad, brief) = 0 to 0
        // сети Android сообщает сразу после подписки, но не мгновенно
        delay(300)
        while (true) {
            val pc = store.pc ?: break
            Pc.name.value = pc.name
            if (nets.isEmpty() && !(store.far && web != null)) { Pc.status.value = Status.NoNet; kick.receive(); bad = 0; continue }
            if (Pc.status.value != Status.Away && Pc.status.value != Status.Unlinked) Pc.status.value = Status.Searching
            val r = runCatching { withContext(Dispatchers.IO) { reach(pc) } }
            val l = r.getOrNull()
            if (l == null) {
                r.exceptionOrNull()?.let { if (it is CancellationException) throw it }
                // «не узнаёт» может ответить и чужое устройство в чужой сети, поэтому ключи не трогаем, а только пробуем реже
                val unknown = (r.exceptionOrNull() as? Refused)?.unknown == true
                Pc.status.value = if (unknown) Status.Unlinked else Status.Away
                bad++
                withTimeoutOrNull(if (unknown) 300_000L else if (nets.isEmpty() && bad > PAUSE.size) FAR_PAUSE else PAUSE[minOf(bad - 1, PAUSE.size - 1)]) { kick.receive() }
                continue
            }
            val since = System.nanoTime()
            val gone = talk(l)
            Pc.lost()
            Pc.quests.value = emptyList()
            Notes.guard(this, emptyList())
            if (gone) { forget(this, store); break }
            Pc.status.value = Status.Searching
            // связь, которая сразу рвётся, не должна крутиться без пауз
            bad = 0
            brief = if (System.nanoTime() - since > 60_000_000_000) 0 else minOf(brief + 1, PAUSE.size)
            if (brief < 3) delay(500) else withTimeoutOrNull(PAUSE[brief - 1]) { kick.receive() }
        }
        stopSelf()
    }

    /** напрямую, а если компьютер не виден и это разрешено — через посредника */
    private fun reach(pc: Saved): Link {
        val k = Vault.sealer(pc.alias) ?: throw IOException("Ключ потерян")
        via = null
        val near = runCatching { if (nets.isEmpty()) throw IOException("Компьютер не найден"); beside(pc, k) }
        val (net, seen) = web to nets.keys.toSet()
        if (near.isSuccess || !store.far || net == null) return near.getOrThrow()
        return try {
            val l = far(pc, k)
            via = net
            // пока здоровались, появилась другая сеть: искать заново, теперь компьютер может быть виден напрямую
            if (web != net || !seen.containsAll(nets.keys)) { l.close(); kick.trySend(Unit); throw IOException("Сеть сменилась") }
            l
        } catch (e: IOException) { throw near.exceptionOrNull() as? Refused ?: e }
    }
    private fun far(pc: Saved, k: Sealer) = dial(Far(room(k)), InetSocketAddress(0), false, pc.id, k).first

    /** прежний адрес, а если компьютера там нет — поиск по сети */
    private fun beside(pc: Saved, k: Sealer): Link {
        var last: Throwable? = null
        fun attempt(host: InetAddress, port: Int): Link? {
            for (s in sockets()) try { return dial(s, InetSocketAddress(host, port), false, pc.id, k).first } catch (e: Throwable) { if (last !is Refused || e is Refused) last = e }
            return null
        }
        runCatching { InetAddress.getByName(pc.host) }.getOrNull()?.let { h -> attempt(h, pc.port)?.let { return it } }
        for ((h, port) in search(k)) attempt(h, port)?.let { store.moved(h.hostAddress ?: pc.host, port); return it }
        throw last ?: IOException("Компьютер не найден")
    }
    /** сначала через домашние сети напрямую, потом как решит Android: так работает и VPN */
    private fun sockets() = nets.filter { !it.value.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }.keys.mapNotNull { n -> runCatching { n.socketFactory.createSocket() }.getOrNull() } + Socket()

    private fun search(k: Sealer): List<kotlin.Pair<InetAddress, Int>> {
        val cm = getSystemService(ConnectivityManager::class.java)
        for (n in nets.keys) {
            val to = cm.getLinkProperties(n)?.linkAddresses?.mapNotNull { a -> (a.address as? Inet4Address)?.takeIf { a.prefixLength in 16..30 }?.let { cast(it, a.prefixLength) } }.orEmpty()
            if (to.isEmpty()) continue
            runCatching {
                DatagramSocket().use { s ->
                    n.bindSocket(s)
                    s.broadcast = true
                    s.soTimeout = 500
                    val nonce = random(32)
                    val m = ask(k, nonce)
                    repeat(3) {
                        for (a in to) s.send(DatagramPacket(m, m.size, a, PORT))
                        try { while (true) { val p = DatagramPacket(ByteArray(64), 64); s.receive(p); here(k, nonce, p.data.copyOf(p.length))?.let { return listOf(p.address to it) } } } catch (_: SocketTimeoutException) {}
                    }
                }
            }
        }
        return emptyList()
    }

    /** true — телефон отвязали на компьютере */
    private suspend fun talk(l: Link): Boolean = coroutineScope {
        live = l
        val out = kotlinx.coroutines.sync.Mutex()
        val post: suspend (JsonObject) -> Boolean = { m -> withContext(Dispatchers.IO) { out.lock(); try { runCatching { l.send(m) }.onFailure { l.close() }.isSuccess } finally { out.unlock() } } }
        var gone = false
        val alive = launch {
            while (true) {
                // раз в четыре минуты и при каждом включении экрана: оборванную связь иначе не заметить
                withTimeoutOrNull(240_000) { kick.receive() }
                if (Pc.status.value != Status.Online) continue
                // отправка в мёртвую сеть может висеть минутами и сама не прервётся: закрыть её снаружи
                val dog = launch { delay(15_000); l.close() }
                if (Pc.ask("ping").isFailure) l.close()
                dog.cancel()
            }
        }
        val awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "mimi:link")
        try {
            withContext(Dispatchers.IO) {
                l.send(buildJsonObject { put("op", "hi") })
                while (isActive) {
                    val j = l.words(0)
                    // телефон мог спать: дать себе время показать вопрос
                    awake.acquire(4000)
                    if ("re" in j) { Pc.answered(j); continue }
                    when (j.str("ev")) {
                        "hi" -> { j.str("pc").takeIf { it.isNotEmpty() }?.let { store.renamed(it); Pc.name.value = it }; store.far = j.flag("far"); Pc.post = post; Pc.status.value = Status.Online }
                        "state" -> Pc.seen(readState(j))
                        "files" -> { val (was, now) = Pc.files.value to readFiles(j); Pc.files.value = now; Notes.files(this@LinkService, now.filter { f -> was.none { it.id == f.id } }) }
                        "guard" -> quests(readQuests(j))
                        "note" -> { event(Event(System.currentTimeMillis(), j.str("title"), j.str("body"), false)); Notes.note(this@LinkService, j.str("title"), j.str("body")) }
                        "cmd" -> Pc.ran(j)
                        "far" -> store.far = j.flag("on")
                        "unlinked" -> { gone = true; break }
                    }
                }
            }
        } catch (_: IOException) {
        } finally { alive.cancel(); live = null; l.close(); runCatching { if (awake.isHeld) awake.release() } }
        gone
    }

    private fun quests(now: List<Quest>) {
        val was = Pc.quests.value
        Pc.quests.value = now
        for (q in now) if (was.none { it.ask == q.ask }) event(Event(System.currentTimeMillis(), "Guard: ${q.name}", q.text, true))
        Notes.guard(this, now)
    }
    private fun event(e: Event) { (application as App).addEvent(e) }

    // -------------------------------------------------------------- файлы

    private suspend fun ready(): Saved? { if (Pc.status.value != Status.Online) { kick.trySend(Unit); withTimeoutOrNull(20_000) { Pc.status.first { it == Status.Online } } ?: return null }; return store.pc }
    private fun side(pc: Saved): Link {
        val k = Vault.sealer(pc.alias) ?: throw IOException("Ключ потерян")
        val now = store.pc ?: pc
        if (via != null) return far(now, k)
        var last: Throwable? = null
        for (s in sockets()) try { return dial(s, InetSocketAddress(now.host, now.port), false, now.id, k).first } catch (e: Throwable) { last = e }
        throw last ?: IOException("Компьютер не отвечает")
    }
    private suspend fun moving(m: Move, f: suspend (Saved, (Long) -> Unit) -> Uri?) {
        Pc.move(m)
        val pc = ready() ?: return Pc.move(m.copy(error = "Компьютер не на связи"))
        val awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "mimi:file")
        awake.acquire(30 * 60_000L)
        var (done, shown) = 0L to 0L
        try {
            val u = withContext(Dispatchers.IO) { f(pc) { done = it; val t = System.currentTimeMillis(); if (t - shown > 80) { shown = t; Pc.move(m.copy(done = it)) } } }
            Pc.move(m.copy(done = m.size, ready = true, uri = u))
        } catch (e: CancellationException) { throw e } catch (e: Exception) { Pc.move(m.copy(done = done, error = if (e is Told) e.message else "Связь прервалась")) } finally { if (awake.isHeld) awake.release() }
    }

    private suspend fun put(u: Uri) {
        val (name, size) = about(this, u)
        moving(Move(Pc.newMove(), name, size, 0, Way.Up)) { pc, at ->
            var tmp: java.io.File? = null
            try {
                // размер бывает неизвестен заранее; тогда сначала сохраняем файл у себя
                var (input, all) = (contentResolver.openInputStream(u) ?: throw Told("Файл не открывается")) to size
                if (size < 0) { tmp = java.io.File.createTempFile("send", null, cacheDir); input.use { i -> tmp.outputStream().use { i.copyTo(it) } }; all = tmp.length(); input = tmp.inputStream() }
                input.use { side(pc).use { l ->
                    l.send(buildJsonObject { put("op", "put"); put("name", name); put("size", all) })
                    l.words().str("err").let { if (it.isNotEmpty()) throw Told(it) }
                    val b = ByteArray(128 * 1024)
                    var sent = 0L
                    while (sent < all) { currentCoroutineContext().ensureActive(); val n = input.read(b, 0, minOf(b.size.toLong(), all - sent).toInt()); if (n <= 0) throw Told("Файл изменился во время отправки"); l.data(b, n); sent += n; at(sent) }
                    if (!l.words(60_000).flag("done")) throw Told("Файл не дошёл целиком")
                } }
            } finally { tmp?.delete() }
            null
        }
    }

    private suspend fun fetch(f: PcFile) = moving(Move(Pc.newMove(), f.name, f.size, 0, Way.Down)) { pc, at ->
        side(pc).use { l ->
            l.send(buildJsonObject { put("op", "get"); put("id", f.id) })
            val h = l.words()
            h.str("err").let { if (it.isNotEmpty()) throw Told(it) }
            val size = h.long("size") ?: 0
            val u = Downloads.create(this, h.str("name")) ?: throw Told("Не получается сохранить файл")
            try {
                contentResolver.openOutputStream(u)!!.use { o ->
                    var got = 0L
                    while (got < size) { currentCoroutineContext().ensureActive(); val d = l.next(30_000) as? Msg.Data ?: throw IOException(); val n = d.b.size - d.from; got += n; if (got > size) throw IOException(); o.write(d.b, d.from, n); at(got) }
                }
                Downloads.done(this, u)
            } catch (e: Throwable) { runCatching { contentResolver.delete(u, null, null) }; throw e }
            l.send(buildJsonObject { put("op", "saved") })
            Notes.saved(this, f.name, u)
            u
        }
    }

    companion object {
        private const val SEND = "send"
        private const val GET = "get"
        /** компьютер выключен: у посредника общий на всех дневной лимит. Включение экрана пробует сразу */
        private const val FAR_PAUSE = 900_000L
        private val PAUSE = longArrayOf(2_000, 5_000, 15_000, 30_000, 60_000, 300_000)

        fun start(c: Context) { runCatching { c.startForegroundService(Intent(c, LinkService::class.java)) } }
        fun send(c: Context, files: List<Uri>) {
            if (files.isEmpty()) return
            val clip = ClipData.newRawUri(null, files[0]).apply { files.drop(1).forEach { addItem(ClipData.Item(it)) } }
            // право читать файл выдано окну; служба получает его вместе с этой просьбой
            c.startForegroundService(Intent(c, LinkService::class.java).setAction(SEND).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION).apply { clipData = clip })
        }
        fun fetch(c: Context, f: PcFile) { c.startForegroundService(Intent(c, LinkService::class.java).setAction(GET).putExtra("id", f.id).putExtra("name", f.name).putExtra("size", f.size)) }

        /** забыть компьютер и стереть ключи */
        fun forget(c: Context, store: Store) {
            store.pc?.let { Vault.drop(it.alias) }
            store.pc = null
            Pc.lost()
            Pc.quests.value = emptyList(); Pc.files.value = emptyList(); Pc.cover.value = null
            Pc.status.value = Status.None
            Notes.guard(c, emptyList())
        }

        /** подключение по коду с экрана. code показывает человеку число для сверки */
        suspend fun pair(c: Context, store: Store, t: Ticket, code: (String) -> Unit): Result<Unit> = withContext(Dispatchers.IO) {
            val alias = "pc." + b64(random(6))
            try {
                val cm = c.getSystemService(ConnectivityManager::class.java)
                @Suppress("DEPRECATION") val near = cm.allNetworks.filter { n -> cm.getNetworkCapabilities(n)?.run { hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) } == true && cm.getNetworkCapabilities(n)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) != true }
                var (link, last) = (null as kotlin.Pair<Link, String>?) to (null as Throwable?)
                for (s in near.mapNotNull { runCatching { it.socketFactory.createSocket() }.getOrNull() } + Socket()) {
                    try { link = dial(s, InetSocketAddress(t.host, t.port), true, t.id, SoftKey(pairKey(t.secret))); break } catch (e: Throwable) { if (last !is Refused) last = e }
                }
                val (l, n) = link ?: return@withContext Result.failure(Told(if (last is Refused) "Код уже не действует. Покажи на компьютере новый" else "Компьютер не отвечает. Проверь, что телефон в той же сети Wi-Fi"))
                val stop = currentCoroutineContext().job.invokeOnCompletion { l.close() }
                l.use {
                    val sign = Vault.newSign(c, alias)
                    l.send(buildJsonObject { put("op", "pair"); put("name", phoneName(c)); if (sign != null) put("sign", b64(sign)) })
                    code(n)
                    val r = l.words(125_000)
                    val (id, key) = unb64(r.str("id")) to unb64(r.str("key"))
                    if (id?.size != 16 || key?.size != 32) return@withContext Result.failure<Unit>(Told("На компьютере отказали в подключении")).also { Vault.drop(alias) }
                    Vault.put(alias, key)
                    key.fill(0)
                    val old = store.pc
                    store.pc = Saved(id, r.str("pc"), t.host, t.port, alias)
                    old?.let { Vault.drop(it.alias) }
                }
                stop.dispose()
                Pc.status.value = Status.Searching
                Result.success(Unit)
            } catch (e: CancellationException) { Vault.drop(alias); throw e } catch (e: Exception) { Vault.drop(alias); Result.failure(Told(if (e is SocketTimeoutException) "На компьютере не ответили за две минуты" else "Связь прервалась. Попробуй ещё раз")) }
        }

        private fun phoneName(c: Context): String = (Settings.Global.getString(c.contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL).take(40)
    }
}

/** ошибка, текст которой можно показать человеку */
class Told(m: String) : Exception(m)

/** широковещательный адрес подсети */
fun cast(a: Inet4Address, prefix: Int): InetAddress { val b = a.address; for (i in 0 until 32) if (i >= prefix) b[i / 8] = (b[i / 8].toInt() or (0x80 shr (i % 8))).toByte(); return InetAddress.getByAddress(b) }

class Boot : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) { if ((i.action == Intent.ACTION_BOOT_COMPLETED || i.action == Intent.ACTION_MY_PACKAGE_REPLACED) && Store(c).pc != null) LinkService.start(c) } }

/** ответ на вопрос Guard прямо из уведомления; «Разрешить» сюда не попадает, для него открывается окно с отпечатком */
class Answer : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        val q = Pc.quests.value.find { it.ask == i.getStringExtra("ask") } ?: return Notes.guard(c, Pc.quests.value)
        val a = q.acts.find { it.v == i.getStringExtra("v") && !it.sign } ?: return
        val wait = goAsync()
        CoroutineScope(Dispatchers.Default).launch {
            try { withTimeoutOrNull(9000) { decide(q, a, null).onFailure { Notes.trouble(c, q, it.message ?: "Не получилось") } } } finally { wait.finish() }
        }
    }
}
suspend fun decide(q: Quest, a: Act, sig: ByteArray?): Result<JsonObject> {
    val r = Pc.ask("guard", "id" to q.id, "ask" to q.ask, "v" to a.v, "sig" to sig?.let(::b64))
    if (r.isSuccess) Pc.quests.update { l -> l.filter { it.ask != q.ask } }
    return r
}
