private let shellcoreStatusReset: Int32 = 2

private func shellcoreTake(_ buffer: ShellcoreBuffer) -> [UInt8] {
    defer { shellcore_buffer_free(buffer) }
    guard let pointer = buffer.ptr, buffer.len > 0 else { return [] }
    return Array(UnsafeBufferPointer(start: pointer, count: Int(buffer.len)))
}

/// Holds the function that the core's worker threads call.
private final class __APP__Wake: @unchecked Sendable {
    var handler: (@Sendable () -> Void)?

    // declared here: a closure written in a main actor context would be isolated to it, and trap
    static let callback: @convention(c) (UnsafeMutableRawPointer?) -> Void = { context in
        Unmanaged<__APP__Wake>.fromOpaque(context!).takeUnretainedValue().handler?()
    }
}

/// Runs the core: sends it events, performs its effects and keeps `view` current.
@MainActor
public final class __APP__Core {
    public let view: __APP__ViewModel
    /// Called with the message of a call that failed.
    public var onError: ((String) -> Void)?
    /// Called after the core panicked and started again.
    public var onReset: ((String) -> Void)?

    nonisolated(unsafe) private let handle: OpaquePointer
    private let wake = __APP__Wake()
    private var tasks: [UInt64: Task<Void, Never>] = [:]
    private var recovering = false
//#if SHELL
    private let effects: any __APP__Effects
//#end SHELL
//#if NETWORK
    private let session: URLSession
//#end NETWORK

    public init(__PARAMETERS__) throws {
        var config = config
        config.schema = __APP__SchemaHash
        let bytes = config.encode()
        let context = Unmanaged.passUnretained(wake).toOpaque()
        let created = bytes.withUnsafeBufferPointer { buffer in
            shellcore_new(buffer.baseAddress, buffer.count, __APP__Wake.callback, context)
        }
        guard let created else {
            throw ShellcoreError.initFailed(String(decoding: shellcoreTake(shellcore_error(nil)), as: UTF8.self))
        }
        var out = ShellcoreBuffer()
        _ = shellcore_view(created, &out)
        view = __APP__ViewModel(try __VIEW__.fromMsgPack(shellcoreTake(out)))
        handle = created
//#if SHELL
        self.effects = effects
//#end SHELL
//#if NETWORK
        self.session = session
//#end NETWORK
        wake.handler = { [weak self] in
            DispatchQueue.main.async { MainActor.assumeIsolated { self?.poll() } }
        }
        run { shellcore_start(handle, $0) }
        refresh()
    }

    deinit {
        shellcore_free(handle)
    }

    public func send(_ event: __EVENT__) {
        let bytes = event.toMsgPack()
        run { out in
            bytes.withUnsafeBufferPointer { shellcore_update(handle, $0.baseAddress, $0.count, out) }
        }
    }

    /// Takes the answers of the core's own handlers. The core asks for it when they are ready.
    public func poll() {
        run { shellcore_poll(handle, $0) }
    }

    /// The recorded session, when `ShellcoreConfig.record` is set.
    public func recording() -> [UInt8] {
        var out = ShellcoreBuffer()
        _ = shellcore_recording(handle, &out)
        return shellcoreTake(out)
    }

    /// The recording that ended in the last panic.
    public func crashRecording() -> [UInt8] {
        var out = ShellcoreBuffer()
        _ = shellcore_crash_recording(handle, &out)
        return shellcoreTake(out)
    }

    public func lastError() -> String {
        String(decoding: shellcoreTake(shellcore_error(handle)), as: UTF8.self)
    }

    private func resolve(_ id: UInt64, _ bytes: [UInt8]) {
        run { out in
            bytes.withUnsafeBufferPointer { shellcore_resolve(handle, id, $0.baseAddress, $0.count, out) }
        }
    }

    private func run(_ call: (UnsafeMutablePointer<ShellcoreBuffer>) -> Int32) {
        var out = ShellcoreBuffer()
        let status = call(&out)
        finish(status, shellcoreTake(out))
    }

    /// Reports the status of a call and performs the requests it returned.
    private func finish(_ status: Int32, _ requests: [UInt8]) {
        if status == shellcoreStatusReset {
            for task in tasks.values { task.cancel() }
            tasks.removeAll()
            onReset?(lastError())
        } else if status != 0 {
            onError?(lastError())
        }
        do {
            var render = status == shellcoreStatusReset
            try perform(requests, &render)
            if render { refresh() }
        } catch {
            onError?("\(error)")
        }
    }

    private func perform(_ bytes: [UInt8], _ render: inout Bool) throws {
        if bytes.isEmpty { return }
        var r = MsgPackReader(bytes)
        for _ in 0..<(try r.readArrayHeader()) {
            let request = try r.readVariantHeader()
            _ = try r.readArrayHeader()
            let id = try r.readUInt()
            if request.name == "Cancel" {
                tasks.removeValue(forKey: id)?.cancel()
                continue
            }
            switch try __EFFECT__.decode(from: &r) {
__CASES__
            }
        }
    }

    private func refresh() {
        var out = ShellcoreBuffer()
        let status = shellcore_view_delta(handle, &out)
        let bytes = shellcoreTake(out)
        if status == 0 {
            do { try view.apply(bytes) } catch { onError?("\(error)") }
        } else if !recovering {
            // a panic in `view` starts the core again; do not loop if it panics again
            recovering = true
            finish(status, bytes)
            recovering = false
        }
    }

    /// Runs `work` and answers the request `id`, unless it is canceled first.
    private func answer(_ id: UInt64, _ work: @escaping @MainActor () async -> [UInt8]) {
        tasks[id] = Task { [weak self] in
            let bytes = await work()
            guard let self, self.tasks.removeValue(forKey: id) != nil else { return }
            self.resolve(id, bytes)
        }
    }

    /// One of the answers to the streaming request `id`.
    private func reply(_ id: UInt64, _ bytes: [UInt8]) {
        if tasks[id] != nil { resolve(id, bytes) }
    }

    /// Tells the core that the streaming request `id` gets no more answers.
    private func end(_ id: UInt64) {
        if tasks.removeValue(forKey: id) != nil { _ = shellcore_cancel(handle, id) }
    }
//#if HTTP

    private static func perform(_ request: __HTTP_REQUEST__, _ session: URLSession) async -> __HTTP_RESULT__ {
        guard let url = URL(string: request.url), url.scheme != nil else {
            return .err(.invalidUrl(request.url))
        }
        var native = URLRequest(url: url)
        native.httpMethod = "\(request.method)".uppercased()
        for header in request.headers { native.addValue(header.value, forHTTPHeaderField: header.name) }
        if !request.body.isEmpty { native.httpBody = Data(request.body) }
        do {
            let (data, response) = try await session.data(for: native)
            guard let response = response as? HTTPURLResponse else {
                return .err(.network("not an HTTP response"))
            }
            let headers = response.allHeaderFields.map { __HTTP_HEADER__(name: "\($0.key)", value: "\($0.value)") }
            let status = UInt16(response.statusCode)
            return .ok(__HTTP_RESPONSE__(status: status, headers: headers, body: [UInt8](data)))
        } catch let error as URLError where error.code == .timedOut {
            return .err(.timeout(error.localizedDescription))
        } catch {
            return .err(.network(error.localizedDescription))
        }
    }
//#end HTTP
//#if SSE

    private func stream(_ id: UInt64, _ request: __SSE_REQUEST__) {
        tasks[id] = Task { [weak self, session] in
            await Self.read(request, session) { self?.reply(id, $0.toMsgPack()) }
            self?.end(id)
        }
    }

    private static func read(
        _ request: __SSE_REQUEST__,
        _ session: URLSession,
        _ report: @MainActor (__SSE_EVENT__) -> Void
    ) async {
        guard let url = URL(string: request.url) else { return report(.error("invalid URL: \(request.url)")) }
        var native = URLRequest(url: url)
        native.timeoutInterval = 86400
        native.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        for header in request.headers { native.addValue(header.value, forHTTPHeaderField: header.name) }
        do {
            let (bytes, response) = try await session.bytes(for: native)
            guard let status = (response as? HTTPURLResponse)?.statusCode, (200..<300).contains(status) else {
                return report(.error("the server refused the stream"))
            }
            report(.open)
            var parser = ShellcoreSseParser()
            for try await byte in bytes {
                if let message = parser.push(byte) {
                    report(.message(event: message.event, data: message.data, id: message.id))
                }
            }
            report(.closed)
        } catch {
            if !Task.isCancelled { report(.error(error.localizedDescription)) }
        }
    }
//#end SSE
}
