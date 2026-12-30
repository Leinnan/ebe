/**
 * Runs the core: sends it events, performs its effects and keeps [view] current. Call every
 * function on the thread of [main], which is the UI thread in an app.
 */
class __APP__Core(
__PARAMETERS__
) : AutoCloseable, WakeListener {
    val view: __APP__ViewModel

    /** Called with the message of a call that failed. */
    var onError: ((String) -> Unit)? = null

    /** Called after the core panicked and started again. */
    var onReset: ((String) -> Unit)? = null

    private var handle: Long
    private var recovering = false

    /** The open requests, each with the function that stops its work. */
    private val running = HashMap<Long, () -> Unit>()
//#if NETWORK
    private val network = java.util.concurrent.Executors.newCachedThreadPool { work ->
        Thread(work, "shellcore-network").apply { isDaemon = true }
    }
//#end NETWORK

    init {
        handle = NativeBridge.nativeNew(config.copy(schema = __APP___SCHEMA_HASH).encode(), this)
        if (handle == 0L) throw ShellcoreException(ShellcoreStatus.ERROR, NativeBridge.nativeError(0L))
        view = __APP__ViewModel(__VIEW__.fromMsgPack(NativeBridge.nativeView(handle).bytes))
        finish(NativeBridge.nativeStart(handle))
        refresh()
    }

    override fun onCoreWake() {
        main.execute { poll() }
    }

    fun send(event: __EVENT__) {
        if (handle != 0L) finish(NativeBridge.nativeUpdate(handle, event.toMsgPack()))
    }

    /** Takes the answers of the core's own handlers. The core asks for it when they are ready. */
    fun poll() {
        if (handle != 0L) finish(NativeBridge.nativePoll(handle))
    }

    /** The recorded session, when [ShellcoreConfig.record] is set. */
    fun recording(): ByteArray = NativeBridge.nativeRecording(handle).bytes

    /** The recording that ended in the last panic. */
    fun crashRecording(): ByteArray = NativeBridge.nativeCrashRecording(handle).bytes

    fun lastError(): String = NativeBridge.nativeError(handle)

    override fun close() {
        if (handle == 0L) return
        for (stop in running.values) stop()
        running.clear()
        NativeBridge.nativeFree(handle)
        handle = 0L
//#if NETWORK
        network.shutdownNow()
//#end NETWORK
    }

    private fun resolve(id: Long, bytes: ByteArray) {
        if (handle != 0L) finish(NativeBridge.nativeResolve(handle, id, bytes))
    }

    /** Reports the status of a call and performs the requests it returned. */
    private fun finish(result: CallResult) {
        if (result.status == ShellcoreStatus.RESET) {
            for (stop in running.values) stop()
            running.clear()
            onReset?.invoke(lastError())
        } else if (result.status != ShellcoreStatus.OK) {
            onError?.invoke(lastError())
        }
        var render = result.status == ShellcoreStatus.RESET
        if (result.bytes.isNotEmpty()) {
            val r = MsgPackReader(result.bytes)
            repeat(r.readArrayHeader()) {
                val request = r.readVariantHeader().first
                r.readArrayHeader()
                val id = r.readUInt()
                if (request == "Cancel") {
                    running.remove(id)?.invoke()
                } else {
                    when (val effect = __EFFECT__.decode(r)) {
__CASES__
                    }
                }
            }
        }
        if (render) refresh()
    }

    private fun refresh() {
        val result = NativeBridge.nativeViewDelta(handle)
        if (result.status == ShellcoreStatus.OK) {
            view.apply(result.bytes)
        } else if (!recovering) {
            // a panic in `view` starts the core again; do not loop if it panics again
            recovering = true
            finish(result)
            recovering = false
        }
    }

    /** Answers the request `id`, unless it is canceled first. Call it from any thread. */
    private fun answer(id: Long, bytes: ByteArray) {
        main.execute { if (running.remove(id) != null) resolve(id, bytes) }
    }

    /** One of the answers to the streaming request `id`. Call it from any thread. */
    private fun reply(id: Long, bytes: ByteArray) {
        main.execute { if (running.containsKey(id)) resolve(id, bytes) }
    }
//#if HTTP

    private fun perform(request: __HTTP_REQUEST__): __HTTP_RESULT__ {
        val url = try {
            java.net.URI(request.url).toURL()
        } catch (e: Exception) {
            return __HTTP_RESULT__.Err(__HTTP_ERROR__.InvalidUrl(request.url))
        }
        return try {
            val connection = url.openConnection() as java.net.HttpURLConnection
            connection.requestMethod = request.method.name.uppercase()
            connection.connectTimeout = 30_000
            connection.readTimeout = 60_000
            for (header in request.headers) connection.addRequestProperty(header.name, header.value)
            if (request.body.isNotEmpty()) {
                connection.doOutput = true
                connection.outputStream.use { it.write(request.body) }
            }
            val status = connection.responseCode
            val stream = if (status < 400) connection.inputStream else connection.errorStream
            val body = stream?.use { it.readBytes() } ?: kotlin.ByteArray(0)
            val headers = connection.headerFields.flatMap { (name, values) ->
                if (name == null) emptyList() else values.map { __HTTP_HEADER__(name, it) }
            }
            __HTTP_RESULT__.Ok(__HTTP_RESPONSE__(status.toUShort(), headers, body))
        } catch (e: java.net.SocketTimeoutException) {
            __HTTP_RESULT__.Err(__HTTP_ERROR__.Timeout(e.message ?: "timed out"))
        } catch (e: java.io.IOException) {
            __HTTP_RESULT__.Err(__HTTP_ERROR__.Network(e.message ?: e.toString()))
        }
    }
//#end HTTP
//#if SSE

    private fun stream(id: Long, request: __SSE_REQUEST__) {
        val stopped = java.util.concurrent.atomic.AtomicBoolean(false)
        var connection: java.net.HttpURLConnection? = null
        running[id] = {
            stopped.set(true)
            val open = connection
            if (open != null) network.execute { open.disconnect() }
        }
        network.execute {
            fun report(event: __SSE_EVENT__) {
                if (!stopped.get()) reply(id, event.toMsgPack())
            }
            try {
                val opened = java.net.URI(request.url).toURL().openConnection() as java.net.HttpURLConnection
                connection = opened
                opened.setRequestProperty("Accept", "text/event-stream")
                for (header in request.headers) opened.addRequestProperty(header.name, header.value)
                if (opened.responseCode !in 200..299) {
                    report(__SSE_EVENT__.Error("the server refused the stream"))
                } else {
                    report(__SSE_EVENT__.Open)
                    val parser = ShellcoreSseParser()
                    opened.inputStream.bufferedReader().use { reader ->
                        while (!stopped.get()) {
                            val line = reader.readLine() ?: break
                            val message = parser.push(line) ?: continue
                            report(__SSE_EVENT__.Message(message.event, message.data, message.id))
                        }
                    }
                    report(__SSE_EVENT__.Closed)
                }
            } catch (e: Exception) {
                report(__SSE_EVENT__.Error(e.message ?: e.toString()))
            }
            // the stream has ended, so the core can forget the request
            main.execute {
                if (running.remove(id) != null && handle != 0L) NativeBridge.nativeCancel(handle, id)
            }
        }
    }
//#end SSE
}
