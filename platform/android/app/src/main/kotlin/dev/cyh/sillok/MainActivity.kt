package dev.cyh.sillok

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.browser.customtabs.CustomTabsIntent

class MainActivity : ComponentActivity() {
    private val screen by viewModels<Screen>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge()
        if (savedInstanceState == null) redirect(intent)
        setContent {
            SillokTheme {
                Root(screen) { url ->
                    val uri = Uri.parse(url)
                    if (uri.scheme == "https") CustomTabsIntent.Builder().build().launchUrl(this, uri)
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        screen.enter()
    }

    override fun onStop() {
        if (!isChangingConfigurations) screen.leave()
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        redirect(intent)
    }

    private fun redirect(event: Intent) {
        val uri = event.data ?: return
        if (uri.scheme != "sillok" || uri.host != "account" || uri.path != "/callback") return
        event.data = null
        screen.callback(uri.toString())
    }
}
