import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

@main
struct SyncMarkWidgetsBundle: WidgetBundle {
    var body: some Widget {
        ReadingLiveActivity()
    }
}

/// The reading session on the Lock Screen and in the Dynamic Island. Timers tick by themselves
/// (`Text(timerInterval:)`); the app only updates the activity when the page changes.
struct ReadingLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: ReadingActivityAttributes.self) { context in
            LockScreenView(state: context.state, stale: context.isStale)
                .padding(16)
                .activityBackgroundTint(Color.black.opacity(0.75))
                .activitySystemActionForegroundColor(.white)
                // Tapping anywhere but the buttons: type a page in the app.
                .widgetURL(ReadingLinks.pageEntry)
        } dynamicIsland: { context in
            let state = context.state
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    PageLabel(state: state).font(.title2.weight(.semibold))
                }
                DynamicIslandExpandedRegion(.trailing) {
                    SessionTimer(state: state).font(.title2.monospacedDigit())
                }
                DynamicIslandExpandedRegion(.center) {
                    Text(state.title).font(.headline).lineLimit(1)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    ControlsRow(stale: context.isStale)
                }
            } compactLeading: {
                Text("p.\(state.page)").monospacedDigit()
            } compactTrailing: {
                SessionTimer(state: state).monospacedDigit().frame(maxWidth: 44)
            } minimal: {
                Text("\(state.page)").monospacedDigit()
            }
            .widgetURL(ReadingLinks.pageEntry)
        }
    }
}

private struct PageLabel: View {
    let state: ReadingActivityAttributes.ContentState

    var body: some View {
        if let total = state.totalPages {
            Text("\(state.page)") + Text(" / \(total)").foregroundColor(.secondary)
        } else {
            Text("p. \(state.page)")
        }
    }
}

/// Time since the session started.
private struct SessionTimer: View {
    let state: ReadingActivityAttributes.ContentState

    var body: some View {
        Text(timerInterval: state.sessionStart...Date.distantFuture, countsDown: false)
            .multilineTextAlignment(.trailing)
    }
}

private struct LockScreenView: View {
    let state: ReadingActivityAttributes.ContentState
    let stale: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline) {
                Image(systemName: "bookmark.fill")
                Text(state.title).font(.headline).lineLimit(1)
                Spacer()
                if stale {
                    Text("Session ended").font(.caption).foregroundColor(.secondary)
                } else {
                    SessionTimer(state: state).font(.headline.monospacedDigit()).frame(maxWidth: 90, alignment: .trailing)
                }
            }
            HStack(alignment: .lastTextBaseline) {
                // The page opens the app's "Go to page" (via widgetURL).
                Link(destination: ReadingLinks.pageEntry) {
                    PageLabel(state: state).font(.system(size: 34, weight: .bold).monospacedDigit())
                }
                if let percentage = state.percentage {
                    Text("\(Int((percentage * 100).rounded()))%").foregroundColor(.secondary)
                }
                Spacer()
                if !stale {
                    VStack(alignment: .trailing, spacing: 0) {
                        Text("this page").font(.caption2).foregroundColor(.secondary)
                        Text(timerInterval: state.pageStart...Date.distantFuture, countsDown: false)
                            .font(.caption.monospacedDigit())
                            .multilineTextAlignment(.trailing)
                            .frame(maxWidth: 70, alignment: .trailing)
                    }
                }
            }
            if let total = state.totalPages, total > 0 {
                ProgressView(value: Double(min(state.page, total)), total: Double(total))
            }
            ControlsRow(stale: stale)
            if let sync = state.syncText {
                Text(sync).font(.caption2).foregroundColor(.secondary)
            } else if state.pending > 0 {
                Text("\(state.pending) waiting to sync").font(.caption2).foregroundColor(.secondary)
            }
        }
        .foregroundColor(.white)
    }
}

/// − / + / End. Interactive on iOS 17+; on iOS 16 the activity only shows the session.
private struct ControlsRow: View {
    let stale: Bool

    var body: some View {
        if #available(iOS 17.0, *) {
            HStack(spacing: 12) {
                Button(intent: TurnPageIntent(forward: false)) {
                    Image(systemName: "minus").frame(maxWidth: .infinity, minHeight: 32)
                }
                .tint(.gray)
                Button(intent: TurnPageIntent(forward: true)) {
                    Image(systemName: "plus").frame(maxWidth: .infinity, minHeight: 32)
                }
                .tint(.teal)
                Button(intent: EndReadingIntent()) {
                    Text("End").frame(minHeight: 32)
                }
                .tint(.red)
            }
            .buttonStyle(.borderedProminent)
            .font(.headline)
        } else {
            Text(stale ? "Open SyncMark to keep reading" : "Tap to go to a page")
                .font(.caption)
                .foregroundColor(.secondary)
        }
    }
}
