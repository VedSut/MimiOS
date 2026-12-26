package app.mimios.phone.core

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import app.mimios.phone.AllowActivity
import app.mimios.phone.MainActivity
import app.mimios.phone.R

/** Уведомления: тихое постоянное, вопросы Guard, сообщения Mimi и файлы */
object Notes {
    const val LINK = 1
    private const val QUIET = "link"
    private const val GUARD = "guard"
    private const val MIMI = "mimi"
    private const val FILES = "files"
    /** что можно выключить в настройках. Своё, а не ссылка на каналы Android: Samsung их по умолчанию прячет */
    val KINDS = listOf(GUARD, MIMI, FILES)
    private const val FIXED = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

    private fun nm(c: Context) = c.getSystemService(NotificationManager::class.java)

    fun channels(c: Context) = nm(c).createNotificationChannels(listOf(
        NotificationChannel(QUIET, "Связь с компьютером", NotificationManager.IMPORTANCE_MIN).apply { description = "Тихое уведомление, пока связь работает. Его можно скрыть"; setShowBadge(false) },
        NotificationChannel(GUARD, "Вопросы Guard", NotificationManager.IMPORTANCE_HIGH).apply { description = "Guard остановил программу и ждёт решения"; enableVibration(true) },
        NotificationChannel(MIMI, "Сообщения Mimi", NotificationManager.IMPORTANCE_DEFAULT).apply { description = "Таймеры, перерывы, заряд устройств, обновления" },
        NotificationChannel(FILES, "Файлы", NotificationManager.IMPORTANCE_DEFAULT).apply { description = "Компьютер прислал файл или файл сохранился на телефоне" },
    ))

    private fun open(c: Context, tab: String) = PendingIntent.getActivity(c, tab.hashCode(), Intent(c, MainActivity::class.java).putExtra("tab", tab).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), FIXED)
    private fun base(c: Context, ch: String) = Notification.Builder(c, ch).setSmallIcon(R.drawable.paw).setColor(c.getColor(R.color.accent)).setAutoCancel(true)
    private fun show(c: Context, tag: String?, id: Int, n: Notification) { if (nm(c).areNotificationsEnabled() && Store(c).wants(n.channelId)) nm(c).notify(tag, id, n) }

    /** выключенное сразу пропадает из шторки, а вопрос Guard, который ещё ждёт, при включении появляется */
    fun want(c: Context, kind: String, on: Boolean) {
        Store(c).want(kind, on)
        if (!on) nm(c).activeNotifications.filter { it.notification.channelId == kind }.forEach { nm(c).cancel(it.tag, it.id) }
        else if (kind == GUARD) guard(c, Pc.quests.value)
    }

    fun link(c: Context, s: Status): Notification = base(c, QUIET).setOngoing(true).setAutoCancel(false).setShowWhen(false).setContentIntent(open(c, "")).setCategory(Notification.CATEGORY_SERVICE)
        .setContentTitle(when (s) { Status.Online -> "На связи с компьютером"; Status.NoNet -> "Жду сеть"; Status.Unlinked -> "Компьютер не узнаёт телефон"; else -> "Ищу компьютер" }).build()
    fun ongoing(c: Context, s: Status) { if (s != Status.None) show(c, null, LINK, link(c, s)) }

    fun guard(c: Context, list: List<Quest>) {
        val m = nm(c)
        // ответили на компьютере или здесь — вопрос исчезает
        for (n in m.activeNotifications) if (n.tag == GUARD && list.none { it.ask.hashCode() == n.id }) m.cancel(GUARD, n.id)
        for (q in list) if (m.activeNotifications.none { it.tag == GUARD && it.id == q.ask.hashCode() }) show(c, GUARD, q.ask.hashCode(), ask(c, q, q.text))
    }
    fun trouble(c: Context, q: Quest, why: String) = show(c, GUARD, q.ask.hashCode(), ask(c, q, why))

    private fun ask(c: Context, q: Quest, text: String): Notification {
        val b = base(c, GUARD).setContentTitle(if (q.frozen) "Guard остановил ${q.name}" else "Guard: ${q.name}").setContentText(text).setStyle(Notification.BigTextStyle().bigText(text + if (q.exe.isEmpty()) "" else "\n" + q.exe))
            .setCategory(Notification.CATEGORY_ERROR).setVisibility(Notification.VISIBILITY_PRIVATE).setAutoCancel(false).setOngoing(false).setContentIntent(open(c, "events"))
        q.acts.forEachIndexed { i, a ->
            val at = q.ask.hashCode() * 31 + i
            val p = if (a.sign) PendingIntent.getActivity(c, at, AllowActivity.intent(c, q, a), FIXED)
                else PendingIntent.getBroadcast(c, at, Intent(c, Answer::class.java).setAction(q.ask + a.v).putExtra("ask", q.ask).putExtra("v", a.v), FIXED)
            b.addAction(Notification.Action.Builder(null as Icon?, a.title, p).setAuthenticationRequired(a.sign).build())
        }
        return b.build()
    }

    private var no = 100
    fun note(c: Context, title: String, body: String) = show(c, MIMI, no++, base(c, MIMI).setContentTitle(title).setContentText(body).setStyle(Notification.BigTextStyle().bigText(body)).setContentIntent(open(c, "events")).build())
    fun files(c: Context, f: List<PcFile>) { if (f.isNotEmpty() && !Pc.shown.value) show(c, FILES, 50, base(c, FILES).setContentTitle(if (f.size == 1) "Файл с компьютера" else "Файлы с компьютера").setContentText(f.joinToString { it.name }).setContentIntent(open(c, "share")).build()) }
    fun saved(c: Context, name: String, u: Uri) {
        if (Pc.shown.value) return
        val i = Intent(Intent.ACTION_VIEW).setDataAndType(u, c.contentResolver.getType(u)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        show(c, FILES, no++, base(c, FILES).setContentTitle("Файл сохранён").setContentText(name).setContentIntent(PendingIntent.getActivity(c, no, i, FIXED)).build())
    }
}
