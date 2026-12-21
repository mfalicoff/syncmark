// Shared by the Runner app and the SyncMarkWidgets extension (target membership: both).

import ActivityKit
import Foundation

/// The reading session's Live Activity. Everything that can change is in the content state, so
/// one activity lasts the whole session even if the book changes.
@available(iOS 16.1, *)
struct ReadingActivityAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var title: String
        var page: Int
        var totalPages: Int?
        /// Share of the book read, 0-1.
        var percentage: Double?
        var sessionStart: Date
        var pageStart: Date
        /// Page times and positions waiting to be sent to BookOrbit.
        var pending: Int
        /// The page against the ebook in BookOrbit, e.g. "In sync with the ebook"; nil when unknown.
        var syncText: String?
    }
}

/// The deep link the Live Activity opens: straight to the "Go to page" dialog.
enum ReadingLinks {
    static let pageEntry = URL(string: "syncmark://page")!
}
