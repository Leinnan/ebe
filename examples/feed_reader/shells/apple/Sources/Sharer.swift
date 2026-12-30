import SwiftUI

#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// The effects that the app performs itself: the share sheet of the platform.
@MainActor
final class Sharer: NSObject, ReaderEffects {
    #if os(macOS)
    private var waiting: CheckedContinuation<Bool, Never>?
    private var picker: NSSharingServicePicker?

    func share(_ request: SharedShare) async -> Bool {
        guard let view = NSApplication.shared.keyWindow?.contentView else { return false }
        finish(false)
        return await withCheckedContinuation { continuation in
            waiting = continuation
            let picker = NSSharingServicePicker(items: [request.title, request.link])
            picker.delegate = self
            self.picker = picker
            picker.show(relativeTo: NSRect(x: view.bounds.maxX - 40, y: view.bounds.maxY - 40, width: 1, height: 1),
                        of: view, preferredEdge: .minY)
        }
    }

    private func finish(_ shared: Bool) {
        waiting?.resume(returning: shared)
        waiting = nil
        picker = nil
    }
    #else
    func share(_ request: SharedShare) async -> Bool {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        guard var top = scene?.keyWindow?.rootViewController else { return false }
        while let next = top.presentedViewController { top = next }
        return await withCheckedContinuation { continuation in
            let sheet = UIActivityViewController(activityItems: [request.title, request.link],
                                                 applicationActivities: nil)
            sheet.completionWithItemsHandler = { _, completed, _, _ in
                continuation.resume(returning: completed)
                sheet.completionWithItemsHandler = nil
            }
            sheet.popoverPresentationController?.sourceView = top.view
            top.present(sheet, animated: true)
        }
    }
    #endif
}

#if os(macOS)
extension Sharer: NSSharingServicePickerDelegate {
    nonisolated func sharingServicePicker(_ picker: NSSharingServicePicker, didChoose service: NSSharingService?) {
        let chosen = service != nil
        MainActor.assumeIsolated { finish(chosen) }
    }
}
#endif
