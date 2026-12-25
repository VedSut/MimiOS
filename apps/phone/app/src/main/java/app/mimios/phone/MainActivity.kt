package app.mimios.phone

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.runtime.*
import app.mimios.phone.core.*
import app.mimios.phone.ui.*

class MainActivity : ComponentActivity() {
    private var tab by mutableStateOf<String?>(null)

    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        if (b == null) tab = intent.getStringExtra("tab")
        setContent {
            Theme {
                val s by Pc.status.collectAsState()
                val notes = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
                Crossfade(s == Status.None, animationSpec = tween(300), label = "main") { none ->
                    if (none) Connect { LinkService.start(this); if (Build.VERSION.SDK_INT >= 33) notes.launch(Manifest.permission.POST_NOTIFICATIONS) } else Home(tab) { tab = null }
                }
            }
        }
    }
    override fun onNewIntent(i: Intent) { super.onNewIntent(i); tab = i.getStringExtra("tab") }
    override fun onStart() { super.onStart(); Pc.shown.value = true; if ((application as App).store.pc != null) LinkService.start(this) }
    override fun onStop() { Pc.shown.value = false; super.onStop() }
}
