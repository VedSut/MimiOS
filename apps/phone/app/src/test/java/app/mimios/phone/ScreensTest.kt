package app.mimios.phone

import android.graphics.Bitmap
import android.graphics.Canvas
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onNodeWithContentDescription
import app.mimios.phone.core.*
import app.mimios.phone.ui.*
import java.io.File
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Экраны на JVM, без телефона и эмулятора. MIMI_SHOTS=папка — сохранить картинки */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w411dp-h891dp-xhdpi", application = App::class)
class ScreensTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val quest = Quest(7, "AAAA", "setup_free.exe", "Пробовала прочитать пароли браузера.", "C:\\Users\\Mimi\\Downloads\\setup_free.exe", true, listOf(Act("jail", "В карантин", false), Act("kill", "Остановить", false), Act("allow", "Разрешить", true)))
    private val state = readState(Json.parseToJsonElement("""{"vol":62,"mute":false,"media":{"title":"Ночные огни большого города","artist":"Тестовый оркестр","on":true,"next":true,"prev":true,"key":"k"},"cpu":23,"gpu":94,"temp":71,"mem":11811160064,"memAll":34359738368,"disk":4,"free":322122547200,"total":999653638144,"fps":143,"playing":true,"game":"Космос","modes":[{"id":"a","name":"Только игра","on":true}]}""").jsonObject)

    private fun shot(name: String, dark: Boolean = false, content: @Composable () -> Unit) {
        rule.mainClock.autoAdvance = false
        rule.activity.runOnUiThread { rule.activity.setContentView(androidx.compose.ui.platform.ComposeView(rule.activity).apply { setContent { Theme(dark) { content() } } }) }
        rule.mainClock.advanceTimeBy(1500)
        rule.runOnIdle {}
        val dir = System.getenv("MIMI_SHOTS") ?: return
        val v = rule.activity.window.decorView
        val b = Bitmap.createBitmap(v.width, v.height, Bitmap.Config.ARGB_8888)
        rule.runOnUiThread { v.draw(Canvas(b)) }
        File(dir, "app_$name${if (dark) "_dark" else ""}.png").outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
    @Composable private fun Frame(tab: Tab, body: @Composable () -> Unit) = Box(Modifier.fillMaxSize().background(pal.back)) { Column { Header("Компьютер", Status.Online, false) {}; body() }; Under(Modifier.align(Alignment.BottomCenter)); Bottom(tab, 1, Modifier.align(Alignment.BottomCenter)) {} }

    @Test fun hello() { for (d in listOf(false, true)) shot("hello", d) { Connect(done = {}) } }
    @Test fun check() = shot("check") { Connect(Step.Check("482 913")) {} }
    @Test fun failed() = shot("failed") { Connect(Step.Failed("Компьютер не отвечает. Проверь, что телефон в той же сети Wi-Fi")) {} }
    @Test fun remote() { for (d in listOf(false, true)) shot("remote", d) { Frame(Tab.Remote) { Remote(state, null, emptyList(), Inset, { _, _ -> }, { _, _ -> }) {} } } }
    @Test fun question() { for (d in listOf(false, true)) shot("question", d) { Frame(Tab.Remote) { Remote(state.copy(playing = false, modes = emptyList()), null, listOf(quest), Inset, { _, _ -> }, { _, _ -> }) {} } } }
    @Test fun apps() {
        val l = listOf(PcApp(1, "Браузер", "Новая вкладка", 3, 12, 1_400_000_000, true, "", "a"), PcApp(2, "Музыка", "Ночные огни большого города, тестовый оркестр", 1, 1, 320_000_000, true, "", "b"), PcApp(3, "Защита игры", "", 1, 0, 90_000_000, false, "Античит: трогать нельзя", "c"))
        shot("apps") { Frame(Tab.Apps) { Apps(l, emptyMap(), Inset, {}, {}) } }
        rule.onNodeWithText("Браузер").performClick()
        rule.mainClock.advanceTimeBy(1500)
        rule.onNodeWithText("Остановить").assertExists()
    }
    @Test fun share() = shot("share") { Frame(Tab.Share) { Share(listOf(PcFile(1, "Отчёт за декабрь.docx", 4_200_000)), listOf(Move(1, "IMG_2031.jpg", 5_000_000, 2_100_000, Way.Up), Move(2, "Видео.mp4", 90_000_000, 90_000_000, Way.Down, ready = true, uri = Uri.EMPTY)), "https://example.com", Inset, {}, {}, {}, {}, {}, {}) } }
    @Test fun events() { shot("events") { Frame(Tab.Events) { Events(emptyList(), listOf(Event(1_800_000_000_000, "Таймер", "Прошло 25 минут", false), Event(1_799_900_000_000, "Guard: setup_free.exe", "Пробовала прочитать пароли браузера.", true)), Inset, { _, _ -> }) {} } }; shot("quiet", true) { Frame(Tab.Events) { Events(emptyList(), emptyList(), Inset, { _, _ -> }) {} } } }
    @Test fun commands() {
        Pc.runs.value = listOf(Run("a", "ipconfig /all", "Настройка протокола IP для Windows\n\n   Имя компьютера  . . . . . . . . . : PC\n", true), Run("b", "ping -n 20 ya.ru"))
        Pc.ran(Json.parseToJsonElement("""{"id":"b","out":"Ответ от 77.88.55.242: время=9мс\n"}""").jsonObject)
        val mid = Pc.runs.value
        assertTrue(mid[1].out.startsWith("Ответ") && !mid[1].done && mid[0].out.startsWith("Настройка"))
        for (d in listOf(false, true)) shot("commands", d) { Box(Modifier.fillMaxSize().background(pal.back)) { Commands(mid, true, true, false, null, {}, {}) { _, _ -> } } }
        shot("commands_off") { Box(Modifier.fillMaxSize().background(pal.back)) { Commands(emptyList(), true, false, false, null, {}, {}) { _, _ -> } } }
        Pc.ran(Json.parseToJsonElement("""{"id":"b","done":true,"code":1,"why":""}""").jsonObject)
        assertEquals(1, Pc.runs.value[1].code)
        Pc.runs.value = listOf(Run("c", "x")); Pc.lost()
        assertTrue(Pc.runs.value[0].done && Pc.runs.value[0].why.isNotEmpty())
        Pc.runs.value = emptyList()
    }
    @Test fun offline() = shot("offline") { Frame(Tab.Remote) { Offline(Status.Away) {} } }
    @Test fun setup() = shot("setup") { Column(Modifier.fillMaxSize().background(pal.back)) { Header("Настройки", Status.Online, true) {}; Setup(rule.activity.application as App, "1.2" to "", {}, {}) {} } }
    @Test fun sheet() = shot("sheet") { Frame(Tab.Remote) { }; BottomSheet(true, {}) { T(Power.Off.ask); T(Power.Off.text); Button("Выключить", Modifier.fillMaxWidth(), Look.Danger) {}; Button("Отмена", Modifier.fillMaxWidth(), Look.Soft) {} } }

    /** весь экран целиком: вкладки переключаются, без связи видно почему */
    @Test fun home() {
        Pc.status.value = Status.Online; Pc.name.value = "Компьютер"; Pc.state.value = state
        shot("home") { Home(null) {} }
        for (t in listOf("Обмен", "События", "Программы", "Пульт")) { rule.onNodeWithText(t).performClick(); rule.mainClock.advanceTimeBy(800) }
        rule.onNodeWithContentDescription("Выключить").performClick()
        rule.mainClock.advanceTimeBy(800)
        rule.onNodeWithText("Выключить компьютер?").assertExists()
        Pc.status.value = Status.Away
        rule.mainClock.advanceTimeBy(1500)
        rule.onNodeWithText("Компьютер не отвечает").assertExists()
    }

    @Test fun icon() {
        val c = rule.activity.getDrawable(R.mipmap.icon) as android.graphics.drawable.AdaptiveIconDrawable
        assertNotNull(c.monochrome)
        val dir = System.getenv("MIMI_SHOTS") ?: return
        val b = Bitmap.createBitmap(432, 432, Bitmap.Config.ARGB_8888)
        rule.activity.getDrawable(R.mipmap.icon)!!.apply { setBounds(0, 0, 432, 432); draw(Canvas(b)) }
        File(dir, "app_icon.png").outputStream().use { b.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test fun updates() {
        fun rel(vararg n: String) = buildJsonObject { putJsonArray("assets") { for (x in n) addJsonObject { put("name", x); put("browser_download_url", "https://github.com/VedSut/MimiOS/releases/download/v1/$x") } } }
        assertEquals("1.10", Updates.find(rel("MimiOS.iso", "MimiPhone-1.2.apk", "MimiPhone-1.10.apk"))!!.first)
        assertNull(Updates.find(rel("Mimi.exe", "MimiPhone-evil.apk")))
        assertNull(Updates.find(Json.parseToJsonElement("""{"assets":[{"name":"MimiPhone-9.apk","browser_download_url":"https://evil.example/MimiPhone-9.apk"}]}""").jsonObject))
        assertTrue(Updates.newer("1.0.1", "1.0") && !Updates.newer("1.0", "1.0") && !Updates.newer("1.0", "1.0.0") && Updates.newer("2", "1.9"))
        assertEquals("192.168.1.255", cast(java.net.InetAddress.getByName("192.168.1.20") as java.net.Inet4Address, 24).hostAddress)
        assertEquals("10.0.3.255", cast(java.net.InetAddress.getByName("10.0.1.7") as java.net.Inet4Address, 22).hostAddress)
    }

    /** вопрос Guard в шторке: кнопки есть, «Разрешить» требует разблокировки, ответили — исчез */
    @Test fun notes() {
        val c = rule.activity.application
        org.robolectric.Shadows.shadowOf(c).grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)
        val nm = c.getSystemService(android.app.NotificationManager::class.java)
        Notes.guard(c, listOf(quest))
        val n = nm.activeNotifications.single().notification
        assertEquals(listOf("В карантин", "Остановить", "Разрешить"), n.actions.map { it.title.toString() })
        assertEquals(listOf(false, false, true), n.actions.map { it.isAuthenticationRequired })
        assertEquals(android.app.NotificationManager.IMPORTANCE_HIGH, nm.getNotificationChannel(n.channelId).importance)
        Notes.guard(c, emptyList())
        assertTrue(nm.activeNotifications.isEmpty())
        // выключенный вид пропадает из шторки и больше не приходит, остальные приходят
        fun kinds() = nm.activeNotifications.map { it.notification.channelId }
        Notes.note(c, "Таймер", "Прошло 25 минут")
        Notes.want(c, "mimi", false)
        Notes.note(c, "Таймер", "Прошло 25 минут")
        Notes.files(c, listOf(PcFile(1, "Отчёт.docx", 1)))
        assertEquals(listOf("files"), kinds())
        Notes.want(c, "guard", false)
        Notes.guard(c, listOf(quest))
        assertEquals(listOf("files"), kinds())
        Pc.quests.value = listOf(quest)
        Notes.want(c, "guard", true)
        assertEquals(setOf("files", "guard"), kinds().toSet())
        Pc.quests.value = emptyList()
    }
}
