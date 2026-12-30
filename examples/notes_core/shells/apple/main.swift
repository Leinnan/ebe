// Drives the generated `NotesCore` against a local feed server, whose base URL is the argument.

import Foundation

@MainActor
final class Effects: NotesEffects {
    var toasts: [String] = []
    var stopped = false

    func share(_ request: NotesShare) async -> Bool {
        request.text == "Alpha"
    }

    func toast(_ request: NotesToast) {
        toasts.append(request.message)
    }

    func watch(_ request: NotesWatch, reply: @escaping @MainActor (String) -> Void) async {
        reply("one")
        reply("two")
        do {
            try await Task.sleep(nanoseconds: 60_000_000_000)
        } catch {
            stopped = true
        }
    }
}

func check(_ condition: Bool, _ message: String) {
    if !condition {
        fputs("ASSERTION FAILED: \(message)\n", stderr)
        exit(1)
    }
}

/// Waits for an answer, which arrives while the main actor is suspended here.
@MainActor
func wait(_ what: String, _ condition: () -> Bool) async {
    for _ in 0..<500 {
        if condition() { return }
        try? await Task.sleep(nanoseconds: 10_000_000)
    }
    check(false, "timed out waiting for \(what)")
}

check(CommandLine.arguments.count == 2, "usage: harness <server URL>")
let server = CommandLine.arguments[1]
let failures = notesFixtureFailures()
check(failures.isEmpty, failures.joined(separator: "\n"))

let directory = FileManager.default.temporaryDirectory
    .appendingPathComponent("shellcore_swift_\(ProcessInfo.processInfo.processIdentifier)").path
let effects = Effects()
let core = try NotesCore(effects: effects, config: ShellcoreConfig(storageDir: directory, record: true))
var errors: [String] = []
var resets: [String] = []
core.onError = { errors.append($0) }
core.onReset = { resets.append($0) }

core.send(.launch)
check(core.view.status == "Launched", "expected Launched, got \(core.view.status)")
core.send(.addNote(title: "Alpha", body: "First note"))
core.send(.addNote(title: "Beta", body: "Second note"))
check(core.view.notes.count == 2, "expected 2 notes")
core.send(.editNote(id: 2, title: "Beta Updated"))
check(core.view.notes[1].title == "Beta Updated", "expected Beta Updated")
check(core.view.notes[0].title == "Alpha", "expected Alpha to stay")

core.send(.configure("not a url"))
core.send(.refreshFeed)
await wait("the URL to be refused") { core.view.status == "Feed error" }

core.send(.configure(server))
core.send(.refreshFeed)
await wait("the feed") { core.view.notes.count == 3 }
check(core.view.notes[2].body == "Remote body", "expected Remote body")
check(core.view.status == "Synced (200)", "unexpected status \(core.view.status)")

core.send(.saveCount)
await wait("the store") { core.view.lastMessage == "saved" }
core.send(.startTimer(15))
await wait("the timer") { core.view.timerDone }

core.send(.connectFeed)
await wait("the live feed") { core.view.connected && core.view.lastMessage == "hello" }
core.send(.disconnectFeed)
check(!core.view.connected, "expected the feed to be disconnected")

core.send(.share(1))
await wait("the share") { core.view.lastMessage == "shared 1" }
check(effects.toasts == ["shared 1"], "expected one toast, got \(effects.toasts)")

core.send(.watch)
await wait("the watched text") { core.view.lastMessage == "two" }
core.send(.unwatch)
await wait("the watch to stop") { effects.stopped }

check(errors.isEmpty, errors.joined(separator: "\n"))
core.send(.triggerPanic)
check(resets.count == 1 && resets[0].contains("intentional proof-app panic"), "unexpected resets \(resets)")
check(core.view.notes.isEmpty, "expected no notes after the reset")
check(!core.crashRecording().isEmpty, "expected the recording of the crash")
core.send(.launch)
check(core.view.status == "Launched", "expected Launched after the reset")

try? FileManager.default.removeItem(atPath: directory)
print("swift harness ok")
