import ActivityKit
import Flutter
import UIKit

/// The `dev.syncmark/live_reading` channel and the reading session's Live Activity.
///
/// Dart → native: `configure(statePath)`, `refresh()`, `requestPermission()`; each answers with
/// a status map. Native → Dart: `changed` after a Live Activity press, `sync` to upload it,
/// `openPageEntry` when the Live Activity's page was tapped (deep link `syncmark://page`).
///
/// Presses from the Live Activity (TurnPageIntent / EndReadingIntent, run in this process) are
/// recorded in Rust with the tap's time and the activity is updated from the result before
/// anything else. The upload needs the login from Dart's secure storage, so it runs in Dart: right
/// away if the app's Flutter engine is up, otherwise the next time the app is opened (it uploads
/// whatever is queued when it comes to the foreground). Nothing is lost either way.
final class LiveReadingPlugin: NSObject, FlutterPlugin, FlutterSceneLifeCycleDelegate {
    static let shared = LiveReadingPlugin()
    static let channelName = "dev.syncmark/live_reading"
    private static let statePathKey = "syncmark.statePath"

    private var channel: FlutterMethodChannel?
    /// Dart's handler is set once `configure` has been called.
    private var dartReady = false
    private var pendingPageEntry = false

    static func register(with registrar: FlutterPluginRegistrar) {
        let channel = FlutterMethodChannel(name: channelName, binaryMessenger: registrar.messenger())
        shared.channel = channel
        registrar.addMethodCallDelegate(shared, channel: channel)
        // For the Live Activity's deep link (Flutter's own deep linking is off in Info.plist, so
        // the app is not sent to a "/page" route it does not have).
        registrar.addSceneDelegate(shared)
    }

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options connectionOptions: UIScene.ConnectionOptions?) -> Bool {
        handle(connectionOptions?.urlContexts ?? [])
    }

    func scene(_ scene: UIScene, openURLContexts URLContexts: Set<UIOpenURLContext>) -> Bool {
        handle(URLContexts)
    }

    private func handle(_ contexts: Set<UIOpenURLContext>) -> Bool {
        guard contexts.contains(where: { $0.url.scheme == ReadingLinks.pageEntry.scheme && $0.url.host == ReadingLinks.pageEntry.host }) else {
            return false
        }
        openPageEntry()
        return true
    }

    /// Called at launch, before any intent can run.
    static func installActionHandler() {
        LiveReadingActions.handler = { action, date in
            await shared.perform(action, at: date)
        }
    }

    private var statePath: String? {
        get { UserDefaults.standard.string(forKey: Self.statePathKey) }
        set { UserDefaults.standard.set(newValue, forKey: Self.statePathKey) }
    }

    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        switch call.method {
        case "configure":
            if let args = call.arguments as? [String: Any], let path = args["statePath"] as? String {
                statePath = path
            }
            dartReady = true
            Task { @MainActor in
                await self.refresh()
                result(self.status())
                if self.pendingPageEntry {
                    self.pendingPageEntry = false
                    self.channel?.invokeMethod("openPageEntry", arguments: nil)
                }
            }
        case "refresh":
            Task { @MainActor in
                await self.refresh()
                result(self.status())
            }
        case "requestPermission":
            // Live Activities need no prompt; the user can turn them off in Settings.
            result(status())
        default:
            result(FlutterMethodNotImplemented)
        }
    }

    private func status() -> [String: Any] {
        guard #available(iOS 16.2, *) else { return ["supported": false] }
        var interactive = false
        if #available(iOS 17.0, *) { interactive = true }
        return [
            "supported": true,
            "notificationsAllowed": ActivityAuthorizationInfo().areActivitiesEnabled,
            "liveUpdates": interactive,
        ]
    }

    /// The Live Activity's page was tapped (`syncmark://page`): open "Go to page" in Dart.
    func openPageEntry() {
        if dartReady, let channel {
            channel.invokeMethod("openPageEntry", arguments: nil)
        } else {
            pendingPageEntry = true
        }
    }

    // MARK: - Live Activity

    @MainActor
    func refresh() async {
        guard let path = statePath else { return }
        let reply = SyncMarkCore.view(path: path)
        if let error = reply.error { NSLog("SyncMark live view: %@", error) }
        await apply(reply.live)
    }

    private func perform(_ action: LiveReadingAction, at date: Date) async {
        guard let path = statePath else { return }
        let reply: LiveReply
        switch action {
        case let .turn(forward): reply = SyncMarkCore.turn(path: path, forward: forward, at: date)
        case .end: reply = SyncMarkCore.end(path: path, at: date)
        }
        if let error = reply.error { NSLog("SyncMark live press: %@", error) }
        await apply(reply.live)
        await MainActor.run {
            guard self.dartReady, let channel = self.channel else { return }
            channel.invokeMethod("changed", arguments: nil)
            channel.invokeMethod("sync", arguments: nil)
        }
    }

    private func apply(_ live: LiveView?) async {
        guard #available(iOS 16.2, *) else { return }
        await ReadingActivityController.apply(live)
    }
}

@available(iOS 16.2, *)
enum ReadingActivityController {
    static func apply(_ live: LiveView?) async {
        let activities = Activity<ReadingActivityAttributes>.activities
        guard let live, live.active, let started = live.sessionStartedAt else {
            for activity in activities {
                await activity.end(nil, dismissalPolicy: .immediate)
            }
            return
        }
        let state = ReadingActivityAttributes.ContentState(
            title: live.title ?? "SyncMark",
            page: live.page,
            totalPages: live.totalPages,
            percentage: live.percentage,
            sessionStart: Date(timeIntervalSince1970: TimeInterval(started)),
            pageStart: Date(timeIntervalSince1970: TimeInterval(live.pageStartedAt ?? started)),
            pending: live.pending,
            syncText: live.syncText
        )
        // Shown as "ended" once the session lapses (no press for the reading policy's max gap).
        let stale = live.endsAt.map { Date(timeIntervalSince1970: TimeInterval($0)) }
        let content = ActivityContent(state: state, staleDate: stale)
        if let current = activities.first {
            await current.update(content)
            for extra in activities.dropFirst() {
                await extra.end(nil, dismissalPolicy: .immediate)
            }
        } else if ActivityAuthorizationInfo().areActivitiesEnabled {
            // Only possible while the app is in the foreground, which is when sessions start.
            do {
                _ = try Activity.request(attributes: ReadingActivityAttributes(), content: content, pushType: nil)
            } catch {
                NSLog("SyncMark: could not start the Live Activity: %@", "\(error)")
            }
        }
    }
}
