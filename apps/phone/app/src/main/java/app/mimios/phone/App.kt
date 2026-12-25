package app.mimios.phone

import android.app.Application
import app.mimios.phone.core.*
import kotlinx.coroutines.flow.update
import kotlinx.serialization.json.*

class App : Application() {
    val store by lazy { Store(this) }

    override fun onCreate() {
        super.onCreate()
        Notes.channels(this)
        Pc.events.value = runCatching { (Json.parseToJsonElement(store.events) as JsonArray).map { it.jsonObject }.map { Event(it.long("at") ?: 0, it.str("t"), it.str("b"), it.flag("g")) } }.getOrDefault(emptyList())
        store.pc?.let { Pc.name.value = it.name; Pc.status.value = Status.Searching }
    }

    @Synchronized fun addEvent(e: Event) { Pc.events.update { (listOf(e) + it).take(100) }; save() }
    @Synchronized fun clearEvents() { Pc.events.value = emptyList(); save() }
    private fun save() { store.events = buildJsonArray { for (e in Pc.events.value) addJsonObject { put("at", e.at); put("t", e.title); put("b", e.body); put("g", e.guard) } }.toString() }
}
