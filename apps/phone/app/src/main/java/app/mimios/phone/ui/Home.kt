package app.mimios.phone.ui

import android.Manifest
import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import app.mimios.phone.AllowActivity
import app.mimios.phone.App
import app.mimios.phone.CommandActivity
import app.mimios.phone.BuildConfig
import app.mimios.phone.R
import app.mimios.phone.core.*
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

enum class Tab(val id: String, val title: String, val icon: ImageVector) { Remote("remote", "Пульт", Icons.Rounded.Tune), Apps("apps", "Программы", Icons.Rounded.Window), Share("share", "Обмен", Icons.Rounded.SwapVert), Events("events", "События", Icons.Rounded.Notifications) }

/** место под шапкой и над полосой вкладок */
val Inset = PaddingValues(16.dp, 6.dp, 16.dp, 120.dp)

@Composable
fun Home(want: String?, wanted: () -> Unit) {
    val c = LocalContext.current
    val app = c.applicationContext as App
    val scope = rememberCoroutineScope()
    var tab by remember { mutableStateOf(Tab.Remote) }
    var settings by remember { mutableStateOf(false) }
    var again by remember { mutableStateOf(false) }
    LaunchedEffect(want) { Tab.entries.find { it.id == want }?.let { tab = it; settings = false }; wanted() }

    val status by Pc.status.collectAsState()
    val name by Pc.name.collectAsState()
    val state by Pc.state.collectAsState()
    val quests by Pc.quests.collectAsState()
    val files by Pc.files.collectAsState()
    val moves by Pc.moves.collectAsState()
    val events by Pc.events.collectAsState()
    val cover by Pc.cover.collectAsState()

    var toast by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(toast) { if (toast != null) { delay(3200); toast = null } }
    var power by remember { mutableStateOf<Power?>(null) }
    var halt by remember { mutableStateOf<PcApp?>(null) }
    var apps by remember { mutableStateOf<List<PcApp>?>(null) }
    val icons = remember { mutableStateMapOf<String, ImageBitmap>() }
    var taken by remember { mutableStateOf<String?>(null) }
    var fresh by remember { mutableStateOf<kotlin.Pair<String, String>?>(null) }

    fun tell(op: String, f: Array<kotlin.Pair<String, Any?>>, then: suspend () -> Unit = {}) { scope.launch { Pc.ask(op, *f).onSuccess { then() }.onFailure { toast = it.message } } }
    suspend fun load() { Pc.ask("apps").onSuccess { r -> val l = readApps(r).sortedByDescending { it.mem }; apps = l; for (a in l) if (a.key !in icons) Pc.ask("icon", "id" to a.id).onSuccess { picture(it.str("png"))?.let(::decode)?.let { p -> icons[a.key] = p } } }.onFailure { toast = it.message } }
    fun answer(q: Quest, a: Act) { if (a.sign) c.startActivity(AllowActivity.intent(c, q, a)) else scope.launch { decide(q, a, null).onFailure { toast = it.message } } }

    LaunchedEffect(tab, status) { if (tab == Tab.Apps && status == Status.Online) while (true) { load(); delay(5000) } }
    LaunchedEffect(Unit) { if (System.currentTimeMillis() - app.store.checked > 24 * 3600_000L) Updates.check().onSuccess { app.store.checked = System.currentTimeMillis(); fresh = it } }

    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { LinkService.send(c, it) }
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(50)) { LinkService.send(c, it) }

    if (again) return Connect(back = { again = false }) { again = false; settings = false; LinkService.start(c) }
    BackHandler(settings || tab != Tab.Remote) { if (settings) settings = false else tab = Tab.Remote }

    Box(Modifier.fillMaxSize().background(pal.back)) {
        Column(Modifier.fillMaxSize().statusBarsPadding().widthIn(max = 620.dp).align(Alignment.TopCenter)) {
            Header(if (settings) "Настройки" else name.ifEmpty { "Компьютер" }, status, settings) { settings = !settings }
            AnimatedContent(if (settings) -1 else tab.ordinal, transitionSpec = {
                val d = if (targetState > initialState) 1 else -1
                (slideInHorizontally(spring(stiffness = 500f)) { it / 8 * d } + fadeIn(tween(200))) togetherWith (slideOutHorizontally(spring(stiffness = 500f)) { -it / 8 * d } + fadeOut(tween(120)))
            }, label = "tab") { t ->
                if (t == -1) Setup(app, fresh, { fresh = it }, { toast = it }) { again = true }
                else if (status != Status.Online && t < 2) Offline(status, app.store.far) { LinkService.start(c) }
                else when (Tab.entries[t]) {
                    Tab.Remote -> Remote(state, cover, quests, Inset, { op, f -> tell(op, f) }, ::answer, { c.startActivity(CommandActivity.intent(c)) }) { w -> if (w.ask.isEmpty()) tell("power", arrayOf("do" to w.op)) { toast = "Компьютер заблокирован" } else power = w }
                    Tab.Apps -> Apps(apps, icons, Inset, { a -> tell("stop", arrayOf("id" to a.id, "hard" to false)) { delay(700); load() } }) { halt = it }
                    Tab.Share -> Share(files, moves, taken, Inset, {
                        val t2 = clip(c)
                        if (t2.isNullOrEmpty()) toast = "На телефоне ничего не скопировано" else tell("clip_set", arrayOf("text" to t2)) { toast = "Готово: на компьютере нажми Ctrl+V" }
                    }, { scope.launch { Pc.ask("clip_get").onSuccess { r -> r.str("text").let { x -> c.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("С компьютера", x)); taken = x.take(400) } }.onFailure { toast = it.message } } },
                        { pick.launch(arrayOf("*/*")) }, { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) }, { LinkService.fetch(c, it) }) { m ->
                        runCatching { c.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(m.uri, m.uri?.let { c.contentResolver.getType(it) }).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)) }.onFailure { toast = "Для этого файла на телефоне нет программы" }
                    }
                    Tab.Events -> Events(quests, events, Inset, ::answer) { app.clearEvents() }
                }
            }
        }
        // под полосой вкладок список не просвечивает
        if (!settings) Under(Modifier.align(Alignment.BottomCenter))
        if (!settings) Bottom(tab, quests.size, Modifier.align(Alignment.BottomCenter)) { tab = it }
        AnimatedVisibility(toast != null, Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 104.dp), enter = fadeIn() + slideInVertically { it / 2 }, exit = fadeOut() + slideOutVertically { it / 2 }) {
            var kept by remember { mutableStateOf("") }
            toast?.let { kept = it }
            T(kept, 14.5.sp, S, pal.onVoice, Modifier.clip(Small).background(pal.voice).padding(18.dp, 14.dp))
        }
        var p by remember { mutableStateOf(Power.Off) }
        power?.let { p = it }
        BottomSheet(power != null, { power = null }) {
            T(p.ask, 21.sp, X); T(p.text, 14.5.sp, M, pal.muted)
            Button(when (p) { Power.Sleep -> "Усыпить"; Power.Restart -> "Перезагрузить"; else -> "Выключить" }, Modifier.fillMaxWidth(), if (p == Power.Sleep) Look.Main else Look.Danger) { power = null; tell("power", arrayOf("do" to p.op)) { toast = "Команда отправлена" } }
            Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) { power = null }
        }
        var h by remember { mutableStateOf<PcApp?>(null) }
        halt?.let { h = it }
        BottomSheet(halt != null, { halt = null }) {
            T("Остановить ${h?.name}?", 21.sp, X); T("Программа закроется сразу, несохранённое пропадёт. Если она отвечает, лучше нажать «Закрыть».", 14.5.sp, M, pal.muted)
            Button("Остановить", Modifier.fillMaxWidth(), Look.Danger) { val a = h; halt = null; if (a != null) tell("stop", arrayOf("id" to a.id, "hard" to true)) { toast = "${a.name}: остановлено"; delay(400); load() } }
            Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) { halt = null }
        }
    }
}

private fun clip(c: Context): String? = runCatching { c.getSystemService(ClipboardManager::class.java).primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(c)?.toString() }.getOrNull()

@Composable
fun Header(title: String, s: Status, settings: Boolean, gear: () -> Unit) = Row(Modifier.fillMaxWidth().padding(22.dp, 12.dp, 16.dp, 10.dp), verticalAlignment = Alignment.CenterVertically) {
    Column(Modifier.weight(1f)) {
        T(title, 25.sp, X, lines = 1)
        if (!settings) Row(verticalAlignment = Alignment.CenterVertically) {
            val dot by animateColorAsState(if (s == Status.Online) pal.ok else pal.warn, label = "dot")
            Box(Modifier.size(8.dp).clip(CircleShape).background(dot))
            Spacer(Modifier.width(7.dp))
            T(when (s) { Status.Online -> "На связи"; Status.NoNet -> "Нет сети"; Status.Unlinked -> "Не узнаёт этот телефон"; Status.Away -> "Не отвечает"; else -> "Ищу…" }, 13.5.sp, M, pal.muted)
        }
    }
    Round(if (settings) Icons.Rounded.Close else Icons.Rounded.Settings, if (settings) "Закрыть настройки" else "Настройки", 48.dp, pal.card, click = gear)
}

@Composable
fun Under(modifier: Modifier) = Box(modifier.fillMaxWidth().background(pal.back).navigationBarsPadding().height(52.dp))

@Composable
fun Bottom(tab: Tab, count: Int, modifier: Modifier, go: (Tab) -> Unit) = Row(modifier.navigationBarsPadding().padding(16.dp, 0.dp, 16.dp, 14.dp).widthIn(max = 520.dp).fillMaxWidth().shadow(14.dp, RoundedCornerShape(30.dp), ambientColor = Color(0x55332119), spotColor = Color(0x55332119)).clip(RoundedCornerShape(30.dp)).background(pal.card).padding(7.dp)) {
    for (t in Tab.entries) {
        val on = t == tab
        val bg by animateColorAsState(if (on) pal.tint else pal.card, tween(220), label = "tab")
        val fg by animateColorAsState(if (on) pal.accent else pal.muted, tween(220), label = "tab")
        Column(Modifier.weight(1f).press(role = Role.Tab) { go(t) }.semantics { selected = on }.clip(RoundedCornerShape(24.dp)).background(bg).padding(vertical = 9.dp), Arrangement.spacedBy(2.dp), Alignment.CenterHorizontally) {
            Box { Glyph(t.icon, 23.dp, fg); if (t == Tab.Events && count > 0) Box(Modifier.align(Alignment.TopEnd).offset(4.dp, (-2).dp).size(10.dp).clip(CircleShape).background(pal.danger)) }
            T(t.title, 11.5.sp, B, fg, lines = 1)
        }
    }
}

@Composable
fun Offline(s: Status, far: Boolean = false, again: () -> Unit) = Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(Inset), horizontalAlignment = Alignment.CenterHorizontally) {
    val (img, t, d) = when (s) {
        Status.NoNet -> if (far) Triple(R.drawable.mimi_sit, "Нет интернета", "Подключись к Wi-Fi или включи мобильный интернет.") else Triple(R.drawable.mimi_sit, "Телефон не в домашней сети", "Подключись к своему Wi-Fi. Чтобы связь работала и вне дома, включи её на компьютере, пока телефон рядом: Mimi Care, вкладка «Телефон».")
        Status.Unlinked -> Triple(R.drawable.mimi_oops, "Компьютер не узнаёт этот телефон", "Скорее всего, его отвязали. Если нет, подожди: бывает, что в чужой сети отвечает другое устройство. Подключить заново можно в настройках.")
        Status.Away -> Triple(R.drawable.mimi_oops, "Компьютер не отвечает", if (far) "Он выключен, спит или без интернета. Проверь и то, что в Mimi Care, во вкладке «Телефон», связь включена." else "Он выключен, спит или в другой сети. Проверь и то, что в Mimi Care, во вкладке «Телефон», связь включена. Для связи вне дома там есть отдельный переключатель.")
        else -> Triple(R.drawable.mimi_work, "Ищу компьютер", "Обычно это пара секунд.")
    }
    Says(img, t, d) { Spacer(Modifier.height(8.dp)); if (s == Status.Searching || s == Status.None) Dots() else Button("Попробовать сейчас", icon = Icons.Rounded.Refresh, click = again) }
}

@SuppressLint("BatteryLife")
@Composable
fun Setup(app: App, fresh: kotlin.Pair<String, String>?, found: (kotlin.Pair<String, String>?) -> Unit, say: (String) -> Unit, again: () -> Unit) {
    val c = LocalContext.current
    val scope = rememberCoroutineScope()
    var free by remember { mutableStateOf(true) }
    var notes by remember { mutableStateOf(true) }
    LifecycleResumeEffect(Unit) {
        free = c.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(c.packageName)
        notes = c.getSystemService(android.app.NotificationManager::class.java).areNotificationsEnabled()
        onPauseOrDispose {}
    }
    val perm = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> notes = ok; if (!ok) c.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, c.packageName)) }
    var sure by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp, 6.dp, 16.dp, 30.dp).navigationBarsPadding(), Arrangement.spacedBy(12.dp)) {
            if (!notes || !free) Card {
                if (!notes) { Line("Уведомления выключены", "Без них вопросы Guard не придут", Icons.Rounded.NotificationsOff); Button("Разрешить уведомления", Modifier.fillMaxWidth()) { if (Build.VERSION.SDK_INT >= 33) perm.launch(Manifest.permission.POST_NOTIFICATIONS) else c.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, c.packageName)) } }
                if (!free) { Line("Android усыпляет Mimi", "Когда экран выключен, вопросы Guard могут опаздывать", Icons.Rounded.BatterySaver); Button("Не усыплять", Modifier.fillMaxWidth(), if (notes) Look.Main else Look.Soft) { runCatching { c.startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:" + c.packageName))) } } }
            }
            Head("Уведомления")
            Card {
                for (k in Notes.KINDS) {
                    val ch = remember { c.getSystemService(android.app.NotificationManager::class.java).getNotificationChannel(k) }
                    var on by remember { mutableStateOf(app.store.wants(k)) }
                    Line(ch.name.toString(), ch.description) { Switch(on, ch.name.toString()) { on = !on; Notes.want(c, k, on) } }
                }
                T("Выключенное не появится в шторке. Вопросы Guard и сообщения останутся в «Событиях», файлы — в «Обмене».", 13.sp, M, pal.muted, Modifier.padding(top = 6.dp))
            }
            Head("Компьютер")
            Card {
                Line(app.store.pc?.name?.ifEmpty { null } ?: "Компьютер", app.store.pc?.let { "Последний адрес ${it.host}" } ?: "Не подключён", Icons.Rounded.Computer)
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) { Button("Подключить заново", Modifier.weight(1f), Look.Soft) { again() }; Button("Забыть", Modifier.weight(1f), Look.Soft) { sure = true } }
            }
            Head("Как это работает")
            Card { T("Дома телефон говорит с компьютером напрямую, по домашней сети.\n\nВне дома связь идёт через сервер-посредник, если на компьютере включено «Связь вне дома». Всё зашифровано ключом, который есть только у телефона и компьютера: посредник пересылает данные, но прочесть их не может.\n\nЧтобы ответить «Разрешить» на вопрос Guard, понадобится отпечаток, лицо или PIN.", 14.5.sp, M, pal.muted) }
            Head("Приложение")
            Card {
                if (fresh != null) { Line("Есть версия ${fresh.first}", "Браузер скачает файл, установку подтвердишь ты", Icons.Rounded.SystemUpdate); Button("Скачать", Modifier.fillMaxWidth()) { runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(fresh.second))) } } }
                else { Line("Версия ${BuildConfig.VERSION_NAME}", "Обновления проверяются раз в день", Icons.Rounded.Info); Button(if (busy) "Проверяю…" else "Проверить обновления", Modifier.fillMaxWidth(), Look.Soft, on = !busy) { busy = true; scope.launch { Updates.check().onSuccess { found(it); if (it == null) say("Новее пока ничего нет") }.onFailure { say("Не получилось проверить: нет интернета или GitHub не ответил") }; busy = false } } }
            }
        }
        BottomSheet(sure, { sure = false }) {
            T("Забыть компьютер?", 21.sp, X); T("Ключ с телефона сотрётся. На компьютере нажми «Отвязать», чтобы убрать телефон и там.", 14.5.sp, M, pal.muted)
            Button("Забыть", Modifier.fillMaxWidth(), Look.Danger) { sure = false; LinkService.forget(app, app.store); c.stopService(Intent(c, LinkService::class.java)) }
            Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) { sure = false }
        }
    }
}
