import Foundation

/// Status codes returned by the shellcore C ABI.
public enum ShellcoreStatus: Int32 {
    case ok = 0
    case error = 1
    case reset = 2
}

/// Errors thrown by the shellcore runtime or MessagePack codec.
public enum ShellcoreError: Error, CustomStringConvertible {
    case initFailed(String)
    case coreError(String)
    case coreReset(String)
    case decodeError(String)

    public var description: String {
        switch self {
        case .initFailed(let msg): return "shellcore init failed: \(msg)"
        case .coreError(let msg): return "shellcore error: \(msg)"
        case .coreReset(let msg): return "shellcore reset: \(msg)"
        case .decodeError(let msg): return "msgpack decode error: \(msg)"
        }
    }
}

/// Minimal MessagePack encoder matching `core::msgpack` / `rmp-serde` byte-for-byte.
public struct MsgPackWriter {
    public private(set) var bytes: [UInt8] = []

    public init() {}

    public mutating func writeNil() {
        bytes.append(0xc0)
    }

    public mutating func writeBool(_ value: Bool) {
        bytes.append(value ? 0xc3 : 0xc2)
    }

    public mutating func writeUInt(_ value: UInt64) {
        if value < 128 {
            bytes.append(UInt8(value))
        } else if value < 256 {
            bytes.append(0xcc)
            bytes.append(UInt8(value))
        } else if value < 65536 {
            bytes.append(0xcd)
            pushBE(value, 2)
        } else if value < 4_294_967_296 {
            bytes.append(0xce)
            pushBE(value, 4)
        } else {
            bytes.append(0xcf)
            pushBE(value, 8)
        }
    }

    public mutating func writeInt(_ value: Int64) {
        if value >= 0 {
            writeUInt(UInt64(value))
        } else if value >= -32 {
            bytes.append(UInt8(bitPattern: Int8(value)))
        } else if value >= -128 {
            bytes.append(0xd0)
            bytes.append(UInt8(bitPattern: Int8(value)))
        } else if value >= -32768 {
            bytes.append(0xd1)
            pushBE(UInt64(bitPattern: value), 2)
        } else if value >= -2_147_483_648 {
            bytes.append(0xd2)
            pushBE(UInt64(bitPattern: value), 4)
        } else {
            bytes.append(0xd3)
            pushBE(UInt64(bitPattern: value), 8)
        }
    }

    public mutating func writeFloat(_ value: Float) {
        bytes.append(0xca)
        pushBE(UInt64(value.bitPattern), 4)
    }

    public mutating func writeDouble(_ value: Double) {
        bytes.append(0xcb)
        pushBE(value.bitPattern, 8)
    }

    public mutating func writeString(_ value: String) {
        let utf8 = Array(value.utf8)
        let n = utf8.count
        if n < 32 {
            bytes.append(0xa0 | UInt8(n))
        } else if n < 256 {
            bytes.append(0xd9)
            bytes.append(UInt8(n))
        } else if n < 65536 {
            bytes.append(0xda)
            pushBE(UInt64(n), 2)
        } else {
            bytes.append(0xdb)
            pushBE(UInt64(n), 4)
        }
        bytes.append(contentsOf: utf8)
    }

    public mutating func writeChar(_ value: Character) {
        writeString(String(value))
    }

    public mutating func writeBytes(_ data: [UInt8]) {
        let n = data.count
        if n < 256 {
            bytes.append(0xc4)
            bytes.append(UInt8(n))
        } else if n < 65536 {
            bytes.append(0xc5)
            pushBE(UInt64(n), 2)
        } else {
            bytes.append(0xc6)
            pushBE(UInt64(n), 4)
        }
        bytes.append(contentsOf: data)
    }

    public mutating func writeArrayHeader(_ count: Int) {
        if count < 16 {
            bytes.append(0x90 | UInt8(count))
        } else if count < 65536 {
            bytes.append(0xdc)
            pushBE(UInt64(count), 2)
        } else {
            bytes.append(0xdd)
            pushBE(UInt64(count), 4)
        }
    }

    public mutating func writeMapHeader(_ count: Int) {
        if count < 16 {
            bytes.append(0x80 | UInt8(count))
        } else if count < 65536 {
            bytes.append(0xde)
            pushBE(UInt64(count), 2)
        } else {
            bytes.append(0xdf)
            pushBE(UInt64(count), 4)
        }
    }

    public mutating func writeRaw(_ raw: [UInt8]) {
        bytes.append(contentsOf: raw)
    }

    private mutating func pushBE(_ value: UInt64, _ count: Int) {
        var i = count
        while i > 0 {
            i -= 1
            bytes.append(UInt8((value >> (i * 8)) & 0xff))
        }
    }
}

/// Minimal MessagePack decoder matching `core::msgpack` / `rmp-serde` byte-for-byte.
public struct MsgPackReader {
    private let bytes: [UInt8]
    public private(set) var pos: Int = 0

    public init(_ bytes: [UInt8]) {
        self.bytes = bytes
    }

    public var isDone: Bool { pos >= bytes.count }

    public func peekNil() -> Bool {
        pos < bytes.count && bytes[pos] == 0xc0
    }

    private mutating func readByte() throws -> UInt8 {
        guard pos < bytes.count else {
            throw ShellcoreError.decodeError("unexpected end of input at byte \(pos)")
        }
        let b = bytes[pos]
        pos += 1
        return b
    }

    private mutating func readBE(_ count: Int) throws -> UInt64 {
        guard pos + count <= bytes.count else {
            throw ShellcoreError.decodeError("unexpected end of input at byte \(pos)")
        }
        var v: UInt64 = 0
        for _ in 0..<count {
            v = (v << 8) | UInt64(bytes[pos])
            pos += 1
        }
        return v
    }

    private mutating func readSlice(_ count: Int) throws -> [UInt8] {
        guard count >= 0 && pos + count <= bytes.count else {
            throw ShellcoreError.decodeError("unexpected end of input at byte \(pos)")
        }
        let slice = Array(bytes[pos..<(pos + count)])
        pos += count
        return slice
    }

    public mutating func readNil() throws {
        let b = try readByte()
        if b == 0xc0 { return }
        if b == 0x90 { return }
        throw ShellcoreError.decodeError("expected nil, got 0x\(String(b, radix: 16))")
    }

    public mutating func readBool() throws -> Bool {
        let b = try readByte()
        if b == 0xc2 { return false }
        if b == 0xc3 { return true }
        throw ShellcoreError.decodeError("expected bool, got 0x\(String(b, radix: 16))")
    }

    public mutating func readUInt() throws -> UInt64 {
        let b = try readByte()
        if b < 0x80 { return UInt64(b) }
        switch b {
        case 0xcc: return try readBE(1)
        case 0xcd: return try readBE(2)
        case 0xce: return try readBE(4)
        case 0xcf: return try readBE(8)
        default:
            throw ShellcoreError.decodeError("expected uint, got 0x\(String(b, radix: 16))")
        }
    }

    public mutating func readInt() throws -> Int64 {
        let b = try readByte()
        if b < 0x80 { return Int64(b) }
        if b >= 0xe0 { return Int64(Int8(bitPattern: b)) }
        switch b {
        case 0xcc: return Int64(try readBE(1))
        case 0xcd: return Int64(try readBE(2))
        case 0xce: return Int64(try readBE(4))
        case 0xcf:
            let u = try readBE(8)
            guard u <= UInt64(Int64.max) else {
                throw ShellcoreError.decodeError("uint64 overflows int64")
            }
            return Int64(u)
        case 0xd0: return Int64(Int8(bitPattern: try readByte()))
        case 0xd1: return Int64(Int16(bitPattern: UInt16(try readBE(2))))
        case 0xd2: return Int64(Int32(bitPattern: UInt32(try readBE(4))))
        case 0xd3: return Int64(bitPattern: try readBE(8))
        default:
            throw ShellcoreError.decodeError("expected int, got 0x\(String(b, radix: 16))")
        }
    }

    public mutating func readFloat() throws -> Float {
        let b = try readByte()
        switch b {
        case 0xca: return Float(bitPattern: UInt32(try readBE(4)))
        case 0xcb: return Float(Double(bitPattern: try readBE(8)))
        default:
            pos -= 1
            return Float(try readInt())
        }
    }

    public mutating func readDouble() throws -> Double {
        let b = try readByte()
        switch b {
        case 0xca: return Double(Float(bitPattern: UInt32(try readBE(4))))
        case 0xcb: return Double(bitPattern: try readBE(8))
        default:
            pos -= 1
            return Double(try readInt())
        }
    }

    public mutating func readString() throws -> String {
        let b = try readByte()
        let len: Int
        if b >= 0xa0 && b <= 0xbf {
            len = Int(b & 0x1f)
        } else if b == 0xd9 {
            len = Int(try readBE(1))
        } else if b == 0xda {
            len = Int(try readBE(2))
        } else if b == 0xdb {
            len = Int(try readBE(4))
        } else if b == 0xc4 {
            len = Int(try readBE(1))
        } else if b == 0xc5 {
            len = Int(try readBE(2))
        } else if b == 0xc6 {
            len = Int(try readBE(4))
        } else {
            throw ShellcoreError.decodeError("expected str, got 0x\(String(b, radix: 16))")
        }
        let data = try readSlice(len)
        guard let str = String(bytes: data, encoding: .utf8) else {
            throw ShellcoreError.decodeError("invalid utf-8 string")
        }
        return str
    }

    public mutating func readChar() throws -> Character {
        let s = try readString()
        guard let ch = s.first, s.count == 1 else {
            throw ShellcoreError.decodeError("expected single char, got \(s)")
        }
        return ch
    }

    public mutating func readBytes() throws -> [UInt8] {
        let b = try readByte()
        if b == 0xc4 { return try readSlice(Int(try readBE(1))) }
        if b == 0xc5 { return try readSlice(Int(try readBE(2))) }
        if b == 0xc6 { return try readSlice(Int(try readBE(4))) }
        if b >= 0x90 && b <= 0x9f {
            let n = Int(b & 0x0f)
            return try readByteArray(n)
        }
        if b == 0xdc { return try readByteArray(Int(try readBE(2))) }
        if b == 0xdd { return try readByteArray(Int(try readBE(4))) }
        throw ShellcoreError.decodeError("expected bin or byte array, got 0x\(String(b, radix: 16))")
    }

    private mutating func readByteArray(_ n: Int) throws -> [UInt8] {
        var out: [UInt8] = []
        out.reserveCapacity(n)
        for _ in 0..<n {
            out.append(UInt8(try readUInt()))
        }
        return out
    }

    public mutating func readArrayHeader() throws -> Int {
        let b = try readByte()
        if b >= 0x90 && b <= 0x9f { return Int(b & 0x0f) }
        if b == 0xdc { return Int(try readBE(2)) }
        if b == 0xdd { return Int(try readBE(4)) }
        throw ShellcoreError.decodeError("expected array, got 0x\(String(b, radix: 16))")
    }

    public mutating func readMapHeader() throws -> Int {
        let b = try readByte()
        if b >= 0x80 && b <= 0x8f { return Int(b & 0x0f) }
        if b == 0xde { return Int(try readBE(2)) }
        if b == 0xdf { return Int(try readBE(4)) }
        throw ShellcoreError.decodeError("expected map, got 0x\(String(b, radix: 16))")
    }

    /// Reads an enum variant header, returning its name and whether a payload value follows.
    public mutating func readVariantHeader() throws -> (name: String, hasPayload: Bool) {
        let b = bytes[pos]
        if (b >= 0xa0 && b <= 0xbf) || b == 0xd9 || b == 0xda || b == 0xdb {
            return (try readString(), false)
        }
        let n = try readMapHeader()
        guard n == 1 else {
            throw ShellcoreError.decodeError("expected 1-entry enum map, got \(n)")
        }
        return (try readString(), true)
    }

    public mutating func skipValue() throws {
        let b = try readByte()
        if b < 0x80 || b >= 0xe0 || b == 0xc0 || b == 0xc2 || b == 0xc3 { return }
        if b >= 0xa0 && b <= 0xbf { _ = try readSlice(Int(b & 0x1f)); return }
        if b >= 0x90 && b <= 0x9f {
            for _ in 0..<Int(b & 0x0f) { try skipValue() }
            return
        }
        if b >= 0x80 && b <= 0x8f {
            for _ in 0..<(Int(b & 0x0f) * 2) { try skipValue() }
            return
        }
        switch b {
        case 0xc4, 0xd9: _ = try readSlice(Int(try readBE(1)))
        case 0xc5, 0xda: _ = try readSlice(Int(try readBE(2)))
        case 0xc6, 0xdb: _ = try readSlice(Int(try readBE(4)))
        case 0xcc, 0xd0: _ = try readBE(1)
        case 0xcd, 0xd1: _ = try readBE(2)
        case 0xce, 0xd2, 0xca: _ = try readBE(4)
        case 0xcf, 0xd3, 0xcb: _ = try readBE(8)
        case 0xdc:
            for _ in 0..<Int(try readBE(2)) { try skipValue() }
        case 0xdd:
            for _ in 0..<Int(try readBE(4)) { try skipValue() }
        case 0xde:
            for _ in 0..<(Int(try readBE(2)) * 2) { try skipValue() }
        case 0xdf:
            for _ in 0..<(Int(try readBE(4)) * 2) { try skipValue() }
        default:
            throw ShellcoreError.decodeError("unsupported msgpack tag 0x\(String(b, radix: 16))")
        }
    }
}

/// Decoded incremental view delta.
public struct ShellcoreViewDelta {
    public enum Patch {
        case value([UInt8])
        case keyed(keys: [[UInt8]], changed: [(index: Int, value: [UInt8])])
    }

    public let full: Bool
    public let fields: [(name: String, patch: Patch)]

    public static func decode(_ bytes: [UInt8]) throws -> ShellcoreViewDelta {
        var r = MsgPackReader(bytes)
        let fn = try r.readArrayHeader()
        guard fn == 2 else { throw ShellcoreError.decodeError("expected 2 fields in ViewDelta") }
        let full = try r.readBool()
        let count = try r.readArrayHeader()
        var fields: [(name: String, patch: Patch)] = []
        fields.reserveCapacity(count)
        for _ in 0..<count {
            let cf = try r.readArrayHeader()
            guard cf == 2 else { throw ShellcoreError.decodeError("expected 2 fields in ChangedField") }
            let name = try r.readString()
            let variant = try r.readVariantHeader()
            if variant.name == "Value" {
                let data = try r.readBytes()
                fields.append((name: name, patch: .value(data)))
            } else if variant.name == "Keyed" {
                let kf = try r.readArrayHeader()
                guard kf == 2 else { throw ShellcoreError.decodeError("expected 2 fields in KeyedListPatch") }
                let kn = try r.readArrayHeader()
                var keys: [[UInt8]] = []
                keys.reserveCapacity(kn)
                for _ in 0..<kn {
                    _ = try r.readArrayHeader()
                    keys.append(try r.readBytes())
                }
                let cn = try r.readArrayHeader()
                var changed: [(index: Int, value: [UInt8])] = []
                changed.reserveCapacity(cn)
                for _ in 0..<cn {
                    _ = try r.readArrayHeader()
                    let idx = Int(try r.readUInt())
                    let val = try r.readBytes()
                    changed.append((index: idx, value: val))
                }
                fields.append((name: name, patch: .keyed(keys: keys, changed: changed)))
            } else {
                throw ShellcoreError.decodeError("unknown FieldPatch variant \(variant.name)")
            }
        }
        return ShellcoreViewDelta(full: full, fields: fields)
    }
}

/// Optional configuration encoded for `shellcore_new`.
public struct ShellcoreConfig {
    public var schema: UInt64?
    public var storageDir: String?
    public var record: Bool
    public var workerThreads: UInt32

    public init(schema: UInt64? = nil, storageDir: String? = nil, record: Bool = false, workerThreads: UInt32 = 0) {
        self.schema = schema
        self.storageDir = storageDir
        self.record = record
        self.workerThreads = workerThreads
    }

    public func encode() -> [UInt8] {
        var w = MsgPackWriter()
        w.writeArrayHeader(4)
        if let s = schema { w.writeUInt(s) } else { w.writeNil() }
        if let d = storageDir { w.writeString(d) } else { w.writeNil() }
        w.writeBool(record)
        w.writeUInt(UInt64(workerThreads))
        return w.bytes
    }
}

/// A value that the core reads and writes.
public protocol ShellcoreValue: Sendable {
    func encode(into w: inout MsgPackWriter)
    static func decode(from r: inout MsgPackReader) throws -> Self
}

extension ShellcoreValue {
    public func toMsgPack() -> [UInt8] {
        var w = MsgPackWriter()
        encode(into: &w)
        return w.bytes
    }

    public static func fromMsgPack(_ bytes: [UInt8]) throws -> Self {
        var r = MsgPackReader(bytes)
        return try decode(from: &r)
    }
}

extension MsgPackWriter {
    public mutating func writeVariant(_ name: String) {
        writeMapHeader(1)
        writeString(name)
    }

    public mutating func writeOptional<T>(_ value: T?, _ item: (inout MsgPackWriter, T) -> Void) {
        if let value { item(&self, value) } else { writeNil() }
    }

    public mutating func writeList<T>(_ list: [T], _ item: (inout MsgPackWriter, T) -> Void) {
        writeArrayHeader(list.count)
        for element in list { item(&self, element) }
    }

    public mutating func writeMap<K: Hashable, V>(
        _ map: [K: V],
        _ key: (inout MsgPackWriter, K) -> Void,
        _ value: (inout MsgPackWriter, V) -> Void
    ) {
        writeMapHeader(map.count)
        for (k, v) in map {
            key(&self, k)
            value(&self, v)
        }
    }
}

extension MsgPackReader {
    public mutating func expectArray(_ count: Int) throws {
        let found = try readArrayHeader()
        guard found == count else {
            throw ShellcoreError.decodeError("expected \(count) fields, found \(found)")
        }
    }

    public mutating func readOptional<T>(_ item: (inout MsgPackReader) throws -> T) throws -> T? {
        if peekNil() {
            try readNil()
            return nil
        }
        return try item(&self)
    }

    public mutating func readList<T>(_ item: (inout MsgPackReader) throws -> T) throws -> [T] {
        let count = try readArrayHeader()
        var out: [T] = []
        out.reserveCapacity(min(count, 4096))
        for _ in 0..<count { out.append(try item(&self)) }
        return out
    }

    public mutating func readMap<K: Hashable, V>(
        _ key: (inout MsgPackReader) throws -> K,
        _ value: (inout MsgPackReader) throws -> V
    ) throws -> [K: V] {
        let count = try readMapHeader()
        var out: [K: V] = [:]
        for _ in 0..<count {
            let k = try key(&self)
            out[k] = try value(&self)
        }
        return out
    }
}

/// Splits the bytes of a `text/event-stream` into its events.
public struct ShellcoreSseParser {
    public struct Message {
        public let event: String
        public let data: String
        public let id: String
    }

    private var line: [UInt8] = []
    private var event = ""
    private var data: [String] = []
    private var lastId = ""

    public init() {}

    /// Takes one byte, and returns the event that it completes, if it completes one.
    public mutating func push(_ byte: UInt8) -> Message? {
        if byte != 10 {
            line.append(byte)
            return nil
        }
        if line.last == 13 { line.removeLast() }
        let text = String(decoding: line, as: UTF8.self)
        line.removeAll(keepingCapacity: true)
        if text.isEmpty {
            defer {
                event = ""
                data = []
            }
            if data.isEmpty { return nil }
            return Message(event: event.isEmpty ? "message" : event, data: data.joined(separator: "\n"), id: lastId)
        }
        if text.hasPrefix(":") { return nil }
        let parts = text.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        var value = parts.count > 1 ? String(parts[1]) : ""
        if value.hasPrefix(" ") { value.removeFirst() }
        switch String(parts[0]) {
        case "event": event = value
        case "data": data.append(value)
        case "id": lastId = value
        default: break
        }
        return nil
    }
}

/// The value of `()`.
public struct ShellcoreUnit: Hashable, Sendable {
    public init() {}
}

extension MsgPackReader {
    public mutating func readUnit() throws -> ShellcoreUnit {
        try readNil()
        return ShellcoreUnit()
    }
}

/// The bytes that `write` writes.
public func shellcoreEncode(_ write: (inout MsgPackWriter) -> Void) -> [UInt8] {
    var w = MsgPackWriter()
    write(&w)
    return w.bytes
}
