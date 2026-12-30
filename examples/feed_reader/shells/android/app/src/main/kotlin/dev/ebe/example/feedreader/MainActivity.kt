package dev.ebe.example.feedreader

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.MaterialTheme
import dev.ebe.shellcore.SharedShare

private const val SHARED = "dev.ebe.example.feedreader.SHARED"

class MainActivity : ComponentActivity() {
    private var answer: ((Boolean) -> Unit)? = null
    private var chosen = false

    /** The chooser reports the app that was picked, and reports nothing when it is dismissed. */
    private val picked = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            chosen = true
        }
    }

    private val sheet = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        answer?.invoke(chosen)
        answer = null
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        registerReceiver(picked, IntentFilter(SHARED), RECEIVER_NOT_EXPORTED)
        // `adb shell am start -n dev.ebe.example.feedreader/.MainActivity -e server <url>`
        val reader = (application as ReaderApplication).reader(intent.getStringExtra("server"))
        reader.presentShare = ::share
        setContent { MaterialTheme { ReaderScreen(reader) } }
    }

    override fun onDestroy() {
        unregisterReceiver(picked)
        super.onDestroy()
    }

    private fun share(request: SharedShare, reply: (Boolean) -> Unit) {
        answer?.invoke(false)
        answer = reply
        chosen = false
        val send = Intent(Intent.ACTION_SEND)
            .setType("text/plain")
            .putExtra(Intent.EXTRA_SUBJECT, request.title)
            .putExtra(Intent.EXTRA_TEXT, request.link)
        val report = PendingIntent.getBroadcast(
            this,
            0,
            Intent(SHARED).setPackage(packageName),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
        sheet.launch(Intent.createChooser(send, request.title, report.intentSender))
    }
}
