package dev.ebe.example.feedreader

import android.app.Application
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.ebe.shellcore.ReaderCore
import dev.ebe.shellcore.ReaderEffects
import dev.ebe.shellcore.ReaderEvent
import dev.ebe.shellcore.SharedShare
import dev.ebe.shellcore.ShellcoreConfig
import java.io.File

/** Starts the core and keeps what only the shell knows about it. */
class Reader(private val application: Application) : ReaderEffects {
    /** A message of the shell itself: a failed call, a reset or a saved file. */
    var notice by mutableStateOf<String?>(null)

    /** Shows the share sheet. The activity on screen sets it. */
    var presentShare: ((SharedShare, (Boolean) -> Unit) -> Unit)? = null

    /** The address used when none is stored. On an emulator, `10.0.2.2` is the host machine. */
    var server = "http://10.0.2.2:8737"

    val core: ReaderCore

    init {
        System.loadLibrary("feed_reader")
        val storage = File(application.filesDir, "feed_reader").apply { mkdirs() }
        core = ReaderCore(
            main = application.mainExecutor,
            effects = this,
            config = ShellcoreConfig(storageDir = storage.path, record = true),
        )
        core.onError = { notice = it }
        core.onReset = {
            notice = "The core started again after: $it"
            launch()
        }
    }

    /** Tells the core to connect, at the start and after a reset. */
    fun launch() = core.send(ReaderEvent.Launch(server))

    override fun share(request: SharedShare, reply: (Boolean) -> Unit) {
        presentShare?.invoke(request, reply) ?: reply(false)
    }

    /** Writes a recording to a file that `replay` of `shellcore::testing` reads. */
    fun export(recording: ByteArray, name: String) {
        if (recording.isEmpty()) {
            notice = "There is no recording."
            return
        }
        val file = File(application.getExternalFilesDir(null) ?: application.filesDir, name)
        file.writeBytes(recording)
        notice = "Saved ${file.path}"
    }
}

class ReaderApplication : Application() {
    /** Made by the first activity, which may name the server. */
    private var reader: Reader? = null

    fun reader(server: String?): Reader = reader ?: Reader(this).also {
        if (server != null) it.server = server
        it.launch()
        reader = it
    }
}
