import SwiftUI

/// Starts the core and keeps what only the shell knows about it.
@MainActor
@Observable
final class Reader {
    let core: ReaderCore
    /// A message of the shell itself: a failed call, a reset or a saved file.
    var notice: String?

    /// The address used when none is stored. `READER_SERVER` overrides it.
    static let server = ProcessInfo.processInfo.environment["READER_SERVER"] ?? "http://127.0.0.1:8737"

    init() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let storage = support.appending(path: "feed_reader")
        try? FileManager.default.createDirectory(at: storage, withIntermediateDirectories: true)
        do {
            core = try ReaderCore(effects: Sharer(), config: ShellcoreConfig(storageDir: storage.path, record: true))
        } catch {
            fatalError("the core did not start: \(error)")
        }
        core.onError = { [weak self] message in self?.notice = message }
        core.onReset = { [weak self] message in
            guard let self else { return }
            self.notice = "The core started again after: \(message)"
            self.core.send(.launch(Self.server))
        }
        core.send(.launch(Self.server))
    }

    /// Writes a recording to a file that `replay` of `shellcore::testing` reads.
    func export(_ recording: [UInt8], as name: String) {
        guard !recording.isEmpty else {
            notice = "There is no recording."
            return
        }
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let file = documents.appending(path: name)
        do {
            try Data(recording).write(to: file)
            notice = "Saved \(file.path)"
        } catch {
            notice = error.localizedDescription
        }
    }
}

@main
struct FeedReaderApp: App {
    @State private var reader = Reader()

    var body: some Scene {
        WindowGroup {
            ContentView(reader: reader)
        }
    }
}
