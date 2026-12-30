// Drives the generated `NotesCore` over JNI against a local feed server, whose base URL is the
// argument.

package dev.ebe.shellcore

import java.nio.file.Files
import java.util.concurrent.Executor
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.system.exitProcess

private class Effects : NotesEffects {
    val toasts = ArrayList<String>()
    var stopped = false

    override fun share(request: NotesShare, reply: (Boolean) -> Unit) {
        reply(request.text == "Alpha")
    }

    override fun toast(request: NotesToast) {
        toasts.add(request.message)
    }

    override fun watch(request: NotesWatch, reply: (String) -> Unit): () -> Unit {
        reply("one")
        reply("two")
        return { stopped = true }
    }
}

/** Stands for the UI thread: work posted to it runs while [wait] runs. */
private val queue = LinkedBlockingQueue<Runnable>()

private fun check(condition: Boolean, message: String) {
    if (!condition) {
        System.err.println("ASSERTION FAILED: $message")
        exitProcess(1)
    }
}

private fun wait(what: String, condition: () -> Boolean) {
    val end = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
    while (!condition()) {
        check(System.nanoTime() < end, "timed out waiting for $what")
        queue.poll(10, TimeUnit.MILLISECONDS)?.run()
    }
}

fun main(arguments: Array<String>) {
    check(arguments.size == 1, "usage: harness <server URL>")
    val server = arguments[0]
    System.load(System.getProperty("shellcore.library") ?: error("missing -Dshellcore.library"))
    System.load(System.getProperty("shellcore.jni") ?: error("missing -Dshellcore.jni"))
    val failures = notesFixtureFailures()
    check(failures.isEmpty(), failures.joinToString("\n"))

    val directory = Files.createTempDirectory("shellcore_kt_").toFile()
    val effects = Effects()
    val errors = ArrayList<String>()
    val resets = ArrayList<String>()
    NotesCore(
        Executor { queue.add(it) },
        effects,
        ShellcoreConfig(storageDir = directory.absolutePath, record = true),
    ).use { core ->
        core.onError = { errors.add(it) }
        core.onReset = { resets.add(it) }

        core.send(NotesEvent.Launch)
        check(core.view.status == "Launched", "expected Launched, got ${core.view.status}")
        core.send(NotesEvent.AddNote("Alpha", "First note"))
        core.send(NotesEvent.AddNote("Beta", "Second note"))
        check(core.view.notes.size == 2, "expected 2 notes")
        core.send(NotesEvent.EditNote(2L, "Beta Updated"))
        check(core.view.notes[1].title == "Beta Updated", "expected Beta Updated")
        check(core.view.notes[0].title == "Alpha", "expected Alpha to stay")

        core.send(NotesEvent.Configure("not a url"))
        core.send(NotesEvent.RefreshFeed)
        wait("the URL to be refused") { core.view.status == "Feed error" }

        core.send(NotesEvent.Configure(server))
        core.send(NotesEvent.RefreshFeed)
        wait("the feed") { core.view.notes.size == 3 }
        check(core.view.notes[2].body == "Remote body", "expected Remote body")
        check(core.view.status == "Synced (200)", "unexpected status ${core.view.status}")

        core.send(NotesEvent.SaveCount)
        wait("the store") { core.view.lastMessage == "saved" }
        core.send(NotesEvent.StartTimer(15L))
        wait("the timer") { core.view.timerDone }

        core.send(NotesEvent.ConnectFeed)
        wait("the live feed") { core.view.connected && core.view.lastMessage == "hello" }
        core.send(NotesEvent.DisconnectFeed)
        check(!core.view.connected, "expected the feed to be disconnected")

        core.send(NotesEvent.Share(1L))
        wait("the share") { core.view.lastMessage == "shared 1" }
        check(effects.toasts == listOf("shared 1"), "expected one toast, got ${effects.toasts}")

        core.send(NotesEvent.Watch)
        wait("the watched text") { core.view.lastMessage == "two" }
        core.send(NotesEvent.Unwatch)
        check(effects.stopped, "expected the watch to stop")

        check(errors.isEmpty(), errors.joinToString("\n"))
        core.send(NotesEvent.TriggerPanic)
        check(resets.size == 1 && "intentional proof-app panic" in resets[0], "unexpected resets $resets")
        check(core.view.notes.isEmpty(), "expected no notes after the reset")
        check(core.crashRecording().isNotEmpty(), "expected the recording of the crash")
        core.send(NotesEvent.Launch)
        check(core.view.status == "Launched", "expected Launched after the reset")
    }
    directory.deleteRecursively()
    println("kotlin harness ok")
}
