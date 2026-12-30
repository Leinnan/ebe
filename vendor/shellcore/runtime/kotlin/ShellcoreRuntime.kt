package dev.ebe.shellcore

import java.io.ByteArrayOutputStream

class CallResult(val status: Int, val bytes: ByteArray)

interface WakeListener {
    fun onCoreWake()
}

object NativeBridge {
    @JvmStatic external fun nativeNew(config: ByteArray, wake: WakeListener?): Long
    @JvmStatic external fun nativeStart(handle: Long): CallResult
    @JvmStatic external fun nativeUpdate(handle: Long, event: ByteArray): CallResult
    @JvmStatic external fun nativeResolve(handle: Long, requestId: Long, output: ByteArray): CallResult
    @JvmStatic external fun nativeCancel(handle: Long, requestId: Long): Int
    @JvmStatic external fun nativePoll(handle: Long): CallResult
    @JvmStatic external fun nativeView(handle: Long): CallResult
    @JvmStatic external fun nativeViewDelta(handle: Long): CallResult
    @JvmStatic external fun nativeRecording(handle: Long): CallResult
    @JvmStatic external fun nativeCrashRecording(handle: Long): CallResult
    @JvmStatic external fun nativeSchema(handle: Long): Long
    @JvmStatic external fun nativeError(handle: Long): String
    @JvmStatic external fun nativeFree(handle: Long)
}

object ShellcoreStatus {
    const val OK = 0
    const val ERROR = 1
    const val RESET = 2
}

class ShellcoreException(val status: Int, message: String) : RuntimeException(message)

class MsgPackWriter {
    private val out = ByteArrayOutputStream()

    fun toByteArray(): ByteArray = out.toByteArray()

    fun writeNil() { out.write(0xc0) }

    fun writeBool(value: Boolean) { out.write(if (value) 0xc3 else 0xc2) }

    fun writeUInt(value: Long) {
        if (value in 0L until 128L) {
            out.write(value.toInt())
        } else if (value in 0L until 256L) {
            out.write(0xcc); out.write(value.toInt())
        } else if (value in 0L until 65536L) {
            out.write(0xcd); pushBE(value, 2)
        } else if (value in 0L until 4_294_967_296L) {
            out.write(0xce); pushBE(value, 4)
        } else {
            out.write(0xcf); pushBE(value, 8)
        }
    }

    fun writeInt(value: Long) {
        if (value >= 0L) {
            writeUInt(value)
        } else if (value >= -32L) {
            out.write(value.toInt() and 0xff)
        } else if (value >= -128L) {
            out.write(0xd0); out.write(value.toInt() and 0xff)
        } else if (value >= -32768L) {
            out.write(0xd1); pushBE(value, 2)
        } else if (value >= -2_147_483_648L) {
            out.write(0xd2); pushBE(value, 4)
        } else {
            out.write(0xd3); pushBE(value, 8)
        }
    }

    fun writeFloat(value: Float) {
        out.write(0xca)
        pushBE(java.lang.Float.floatToRawIntBits(value).toLong() and 0xffffffffL, 4)
    }

    fun writeDouble(value: Double) {
        out.write(0xcb)
        pushBE(java.lang.Double.doubleToRawLongBits(value), 8)
    }

    fun writeString(value: String) {
        val data = value.toByteArray(Charsets.UTF_8)
        val n = data.size
        when {
            n < 32 -> out.write(0xa0 or n)
            n < 256 -> { out.write(0xd9); out.write(n) }
            n < 65536 -> { out.write(0xda); pushBE(n.toLong(), 2) }
            else -> { out.write(0xdb); pushBE(n.toLong(), 4) }
        }
        out.write(data)
    }

    fun writeChar(value: Char) { writeString(value.toString()) }

    fun writeBytes(data: ByteArray) {
        val n = data.size
        when {
            n < 256 -> { out.write(0xc4); out.write(n) }
            n < 65536 -> { out.write(0xc5); pushBE(n.toLong(), 2) }
            else -> { out.write(0xc6); pushBE(n.toLong(), 4) }
        }
        out.write(data)
    }

    fun writeArrayHeader(count: Int) {
        when {
            count < 16 -> out.write(0x90 or count)
            count < 65536 -> { out.write(0xdc); pushBE(count.toLong(), 2) }
            else -> { out.write(0xdd); pushBE(count.toLong(), 4) }
        }
    }

    fun writeMapHeader(count: Int) {
        when {
            count < 16 -> out.write(0x80 or count)
            count < 65536 -> { out.write(0xde); pushBE(count.toLong(), 2) }
            else -> { out.write(0xdf); pushBE(count.toLong(), 4) }
        }
    }

    fun writeRaw(raw: ByteArray) { out.write(raw) }

    private fun pushBE(value: Long, count: Int) {
        var i = count
        while (i > 0) {
            i -= 1
            out.write(((value ushr (i * 8)) and 0xffL).toInt())
        }
    }
}

class MsgPackReader(private val bytes: ByteArray) {
    var pos: Int = 0
        private set

    val isDone: Boolean get() = pos >= bytes.size

    fun peekNil(): Boolean = pos < bytes.size && (bytes[pos].toInt() and 0xff) == 0xc0

    private fun readU8(): Int {
        if (pos >= bytes.size) throw IllegalStateException("unexpected end of input at byte $pos")
        return bytes[pos++].toInt() and 0xff
    }

    private fun readBE(count: Int): Long {
        if (pos + count > bytes.size) throw IllegalStateException("unexpected end of input at byte $pos")
        var v = 0L
        repeat(count) {
            v = (v shl 8) or (bytes[pos++].toLong() and 0xffL)
        }
        return v
    }

    private fun readSlice(count: Int): ByteArray {
        if (count < 0 || pos + count > bytes.size) throw IllegalStateException("unexpected end of input at byte $pos")
        val slice = bytes.copyOfRange(pos, pos + count)
        pos += count
        return slice
    }

    fun readNil() {
        val b = readU8()
        if (b == 0xc0 || b == 0x90) return
        throw IllegalStateException("expected nil, got 0x${b.toString(16)}")
    }

    fun readBool(): Boolean = when (val b = readU8()) {
        0xc2 -> false
        0xc3 -> true
        else -> throw IllegalStateException("expected bool, got 0x${b.toString(16)}")
    }

    fun readUInt(): Long {
        val b = readU8()
        if (b < 0x80) return b.toLong()
        return when (b) {
            0xcc -> readBE(1)
            0xcd -> readBE(2)
            0xce -> readBE(4)
            0xcf -> readBE(8)
            else -> throw IllegalStateException("expected uint, got 0x${b.toString(16)}")
        }
    }

    fun readInt(): Long {
        val b = readU8()
        if (b < 0x80) return b.toLong()
        if (b >= 0xe0) return b.toByte().toLong()
        return when (b) {
            0xcc -> readBE(1)
            0xcd -> readBE(2)
            0xce -> readBE(4)
            0xcf -> readBE(8)
            0xd0 -> readU8().toByte().toLong()
            0xd1 -> readBE(2).toShort().toLong()
            0xd2 -> readBE(4).toInt().toLong()
            0xd3 -> readBE(8)
            else -> throw IllegalStateException("expected int, got 0x${b.toString(16)}")
        }
    }

    fun readFloat(): Float {
        val b = readU8()
        return when (b) {
            0xca -> java.lang.Float.intBitsToFloat(readBE(4).toInt())
            0xcb -> java.lang.Double.longBitsToDouble(readBE(8)).toFloat()
            else -> { pos -= 1; readInt().toFloat() }
        }
    }

    fun readDouble(): Double {
        val b = readU8()
        return when (b) {
            0xca -> java.lang.Float.intBitsToFloat(readBE(4).toInt()).toDouble()
            0xcb -> java.lang.Double.longBitsToDouble(readBE(8))
            else -> { pos -= 1; readInt().toDouble() }
        }
    }

    fun readString(): String {
        val b = readU8()
        val len = when {
            b in 0xa0..0xbf -> b and 0x1f
            b == 0xd9 || b == 0xc4 -> readBE(1).toInt()
            b == 0xda || b == 0xc5 -> readBE(2).toInt()
            b == 0xdb || b == 0xc6 -> readBE(4).toInt()
            else -> throw IllegalStateException("expected str, got 0x${b.toString(16)}")
        }
        return String(readSlice(len), Charsets.UTF_8)
    }

    fun readChar(): Char {
        val s = readString()
        if (s.length != 1) throw IllegalStateException("expected single char, got $s")
        return s[0]
    }

    fun readBytes(): ByteArray {
        val b = readU8()
        return when {
            b == 0xc4 -> readSlice(readBE(1).toInt())
            b == 0xc5 -> readSlice(readBE(2).toInt())
            b == 0xc6 -> readSlice(readBE(4).toInt())
            b in 0x90..0x9f -> ByteArray(b and 0x0f) { readUInt().toByte() }
            b == 0xdc -> ByteArray(readBE(2).toInt()) { readUInt().toByte() }
            b == 0xdd -> ByteArray(readBE(4).toInt()) { readUInt().toByte() }
            else -> throw IllegalStateException("expected bin, got 0x${b.toString(16)}")
        }
    }

    fun readArrayHeader(): Int {
        val b = readU8()
        return when {
            b in 0x90..0x9f -> b and 0x0f
            b == 0xdc -> readBE(2).toInt()
            b == 0xdd -> readBE(4).toInt()
            else -> throw IllegalStateException("expected array, got 0x${b.toString(16)}")
        }
    }

    fun readMapHeader(): Int {
        val b = readU8()
        return when {
            b in 0x80..0x8f -> b and 0x0f
            b == 0xde -> readBE(2).toInt()
            b == 0xdf -> readBE(4).toInt()
            else -> throw IllegalStateException("expected map, got 0x${b.toString(16)}")
        }
    }

    fun readVariantHeader(): Pair<String, Boolean> {
        val b = bytes[pos].toInt() and 0xff
        if (b in 0xa0..0xbf || b == 0xd9 || b == 0xda || b == 0xdb) {
            return Pair(readString(), false)
        }
        val n = readMapHeader()
        if (n != 1) throw IllegalStateException("expected 1-entry enum map, got $n")
        return Pair(readString(), true)
    }

    fun skipValue() {
        val b = readU8()
        when {
            b < 0x80 || b >= 0xe0 || b == 0xc0 || b == 0xc2 || b == 0xc3 -> {}
            b in 0xa0..0xbf -> readSlice(b and 0x1f)
            b in 0x90..0x9f -> repeat(b and 0x0f) { skipValue() }
            b in 0x80..0x8f -> repeat((b and 0x0f) * 2) { skipValue() }
            b == 0xc4 || b == 0xd9 -> readSlice(readBE(1).toInt())
            b == 0xc5 || b == 0xda -> readSlice(readBE(2).toInt())
            b == 0xc6 || b == 0xdb -> readSlice(readBE(4).toInt())
            b == 0xcc || b == 0xd0 -> readBE(1)
            b == 0xcd || b == 0xd1 -> readBE(2)
            b == 0xce || b == 0xd2 || b == 0xca -> readBE(4)
            b == 0xcf || b == 0xd3 || b == 0xcb -> readBE(8)
            b == 0xdc -> repeat(readBE(2).toInt()) { skipValue() }
            b == 0xdd -> repeat(readBE(4).toInt()) { skipValue() }
            b == 0xde -> repeat(readBE(2).toInt() * 2) { skipValue() }
            b == 0xdf -> repeat(readBE(4).toInt() * 2) { skipValue() }
            else -> throw IllegalStateException("unsupported msgpack tag 0x${b.toString(16)}")
        }
    }
}

sealed class FieldPatch {
    data class Value(val bytes: ByteArray) : FieldPatch()
    data class Keyed(val keys: List<ByteArray>, val changed: List<Pair<Int, ByteArray>>) : FieldPatch()
}

data class ViewDelta(val full: Boolean, val fields: List<Pair<String, FieldPatch>>) {
    companion object {
        fun decode(bytes: ByteArray): ViewDelta {
            val r = MsgPackReader(bytes)
            val fn = r.readArrayHeader()
            if (fn != 2) throw IllegalStateException("expected 2 fields in ViewDelta")
            val full = r.readBool()
            val count = r.readArrayHeader()
            val fields = List(count) {
                val cf = r.readArrayHeader()
                if (cf != 2) throw IllegalStateException("expected 2 fields in ChangedField")
                val name = r.readString()
                val variant = r.readVariantHeader()
                when (variant.first) {
                    "Value" -> Pair(name, FieldPatch.Value(r.readBytes()))
                    "Keyed" -> {
                        val kf = r.readArrayHeader()
                        if (kf != 2) throw IllegalStateException("expected 2 fields in KeyedListPatch")
                        val kn = r.readArrayHeader()
                        val keys = List(kn) {
                            r.readArrayHeader()
                            r.readBytes()
                        }
                        val cn = r.readArrayHeader()
                        val changed = List(cn) {
                            r.readArrayHeader()
                            Pair(r.readUInt().toInt(), r.readBytes())
                        }
                        Pair(name, FieldPatch.Keyed(keys, changed))
                    }
                    else -> throw IllegalStateException("unknown FieldPatch variant ${variant.first}")
                }
            }
            return ViewDelta(full, fields)
        }
    }
}

data class ShellcoreConfig(
    val schema: Long? = null,
    val storageDir: String? = null,
    val record: Boolean = false,
    val workerThreads: Int = 0,
) {
    fun encode(): ByteArray {
        val w = MsgPackWriter()
        w.writeArrayHeader(4)
        if (schema != null) w.writeUInt(schema) else w.writeNil()
        if (storageDir != null) w.writeString(storageDir) else w.writeNil()
        w.writeBool(record)
        w.writeUInt(workerThreads.toLong())
        return w.toByteArray()
    }
}

/** A value that the core reads and writes. */
interface ShellcoreValue {
    fun encode(w: MsgPackWriter)

    fun toMsgPack(): ByteArray {
        val w = MsgPackWriter()
        encode(w)
        return w.toByteArray()
    }
}

/** Reads one type of value; implemented by its companion object. */
interface ShellcoreDecoder<T> {
    fun decode(r: MsgPackReader): T

    fun fromMsgPack(bytes: ByteArray): T = decode(MsgPackReader(bytes))
}

fun MsgPackWriter.writeVariant(name: String) {
    writeMapHeader(1)
    writeString(name)
}

fun <T> MsgPackWriter.writeOptional(value: T?, item: (T) -> Unit) {
    if (value != null) item(value) else writeNil()
}

fun <T> MsgPackWriter.writeList(list: List<T>, item: (T) -> Unit) {
    writeArrayHeader(list.size)
    for (element in list) item(element)
}

fun <K, V> MsgPackWriter.writeMap(map: Map<K, V>, key: (K) -> Unit, value: (V) -> Unit) {
    writeMapHeader(map.size)
    for ((k, v) in map) {
        key(k)
        value(v)
    }
}

fun MsgPackReader.expectArray(count: Int) {
    val found = readArrayHeader()
    check(found == count) { "expected $count fields, found $found" }
}

fun <T> MsgPackReader.readOptional(item: () -> T): T? {
    if (peekNil()) {
        readNil()
        return null
    }
    return item()
}

fun <T> MsgPackReader.readList(item: () -> T): List<T> = List(readArrayHeader()) { item() }

fun <K, V> MsgPackReader.readMap(key: () -> K, value: () -> V): Map<K, V> {
    val count = readMapHeader()
    val out = LinkedHashMap<K, V>()
    repeat(count) {
        val k = key()
        out[k] = value()
    }
    return out
}

/** Splits the lines of a `text/event-stream` into its events. */
class ShellcoreSseParser {
    class Message(val event: String, val data: String, val id: String)

    private var event = ""
    private val data = ArrayList<String>()
    private var lastId = ""

    /** Takes one line, and returns the event that it completes, if it completes one. */
    fun push(line: String): Message? {
        if (line.isEmpty()) {
            val message =
                if (data.isEmpty()) null
                else Message(event.ifEmpty { "message" }, data.joinToString("\n"), lastId)
            event = ""
            data.clear()
            return message
        }
        if (line.startsWith(":")) return null
        val field = line.substringBefore(':')
        val value = line.substringAfter(':', "").removePrefix(" ")
        when (field) {
            "event" -> event = value
            "data" -> data.add(value)
            "id" -> lastId = value
        }
        return null
    }
}

/** The bytes that [write] writes. */
fun shellcoreEncode(write: (MsgPackWriter) -> Unit): ByteArray {
    val w = MsgPackWriter()
    write(w)
    return w.toByteArray()
}
