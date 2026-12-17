// Shared by the Runner app and the SyncMarkWidgets extension (target membership: both).
//
// The Live Activity's buttons. As LiveActivityIntents they run in the app's process (iOS starts
// it in the background if needed), where LiveReadingPlugin sets `LiveReadingActions.handler`
// to record the press in Rust and update the activity. The extension only needs the types.

import AppIntents
import Foundation

enum LiveReadingAction {
    case turn(forward: Bool)
    case end
}

enum LiveReadingActions {
    /// Set by the app at launch (LiveReadingPlugin). Never set in the widget extension.
    static var handler: ((LiveReadingAction, Date) async -> Void)?

    static func perform(_ action: LiveReadingAction) async {
        // The time of the tap, taken before anything else.
        let now = Date()
        await handler?(action, now)
    }
}

@available(iOS 17.0, *)
struct TurnPageIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "Turn page"
    static var isDiscoverable: Bool = false

    @Parameter(title: "Forward")
    var forward: Bool

    init() {
        forward = true
    }

    init(forward: Bool) {
        self.forward = forward
    }

    func perform() async throws -> some IntentResult {
        await LiveReadingActions.perform(.turn(forward: forward))
        return .result()
    }
}

@available(iOS 17.0, *)
struct EndReadingIntent: LiveActivityIntent {
    static var title: LocalizedStringResource = "End reading"
    static var isDiscoverable: Bool = false

    init() {}

    func perform() async throws -> some IntentResult {
        await LiveReadingActions.perform(.end)
        return .result()
    }
}
