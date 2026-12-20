package dev.cyh.sillok

import android.content.Intent
import android.content.ActivityNotFoundException
import androidx.core.net.toUri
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
                    val uri = url.toUri()
                    if (uri.scheme == "https") {
                        try {
                            CustomTabsIntent.Builder().build().launchUrl(this, uri)
                        } catch (_: ActivityNotFoundException) {
                            screen.issue = "Install a browser to continue signing in."
                        } catch (_: SecurityException) {
                            screen.issue = "This device blocks opening the sign-in page."
                        }
                    }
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
