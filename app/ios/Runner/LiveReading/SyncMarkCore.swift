import Foundation

/// The Rust core's lock-screen C ABI (app/rust/src/native.rs), from the same syncmark_ffi
/// library Dart loads, so Swift and Dart share one in-process copy of the state.
///
/// Flutter's native-assets build embeds the library as a framework in Runner.app/Frameworks and
/// Dart opens it with dlopen at runtime; the Runner binary is not linked against it. So the
/// symbols are looked up the same way: dlopen the framework (the same image if Dart already
/// loaded it), then dlsym.
enum SyncMarkCore {
    private typealias ViewFn = @convention(c) (UnsafePointer<CChar>, Int64) -> UnsafeMutablePointer<CChar>?
    private typealias TurnFn = @convention(c) (UnsafePointer<CChar>, Int32, Int64) -> UnsafeMutablePointer<CChar>?
    private typealias FreeFn = @convention(c) (UnsafeMutablePointer<CChar>?) -> Void

    /// The library handle, or `RTLD_DEFAULT` if the symbols are already linked in.
    private static let handle: UnsafeMutableRawPointer? = {
        if dlsym(UnsafeMutableRawPointer(bitPattern: -2), "syncmark_live_view") != nil {
            return UnsafeMutableRawPointer(bitPattern: -2) // RTLD_DEFAULT
        }
        let fm = FileManager.default
        guard let frameworks = Bundle.main.privateFrameworksURL,
              let names = try? fm.contentsOfDirectory(atPath: frameworks.path)
        else { return nil }
        for name in names where name.hasSuffix(".framework") && name.contains("syncmark_ffi") {
            let binary = frameworks.appendingPathComponent(name)
                .appendingPathComponent(String(name.dropLast(".framework".count)))
            if let h = dlopen(binary.path, RTLD_NOW | RTLD_GLOBAL) { return h }
            let error = dlerror().map { String(cString: $0) } ?? "unknown error"
            NSLog("SyncMark: dlopen %@ failed: %@", binary.path, error)
        }
        NSLog("SyncMark: syncmark_ffi framework not found in %@", frameworks.path)
        return nil
    }()

    private static func symbol<T>(_ name: String, as _: T.Type) -> T? {
        guard let handle, let sym = dlsym(handle, name) else { return nil }
        return unsafeBitCast(sym, to: T.self)
    }

    private static func reply(_ raw: UnsafeMutablePointer<CChar>?) -> LiveReply {
        guard let raw else { return LiveReply(live: nil, error: "no reply") }
        defer { symbol("syncmark_live_free", as: FreeFn.self)?(raw) }
        let data = Data(String(cString: raw).utf8)
        return (try? JSONDecoder().decode(LiveReply.self, from: data)) ?? LiveReply(live: nil, error: "bad reply")
    }

    private static func unix(_ date: Date) -> Int64 { Int64(date.timeIntervalSince1970) }

    static func view(path: String, at date: Date = Date()) -> LiveReply {
        guard let f = symbol("syncmark_live_view", as: ViewFn.self) else { return .unavailable }
        return path.withCString { reply(f($0, unix(date))) }
    }

    static func turn(path: String, forward: Bool, at date: Date) -> LiveReply {
        guard let f = symbol("syncmark_live_turn", as: TurnFn.self) else { return .unavailable }
        return path.withCString { reply(f($0, forward ? 1 : -1, unix(date))) }
    }

    static func end(path: String, at date: Date) -> LiveReply {
        guard let f = symbol("syncmark_live_end", as: ViewFn.self) else { return .unavailable }
        return path.withCString { reply(f($0, unix(date))) }
    }
}

/// `{"live": LiveView | null, "error": string | null}`; see native.rs.
struct LiveReply: Decodable {
    var live: LiveView?
    var error: String?

    static let unavailable = LiveReply(live: nil, error: "syncmark_ffi not loaded")
}

struct LiveView: Decodable {
    var active: Bool
    var title: String?
    var page: Int
    var totalPages: Int?
    var percentage: Double?
    var sessionStartedAt: Int64?
    var pageStartedAt: Int64?
    var endsAt: Int64?
    var pending: Int
    var hardwareSource: Bool
    /// The page against the ebook in BookOrbit, one short line (e.g. "In sync with the ebook").
    var syncText: String?

    enum CodingKeys: String, CodingKey {
        case active, title, page, percentage, pending
        case totalPages = "total_pages"
        case sessionStartedAt = "session_started_at"
        case pageStartedAt = "page_started_at"
        case endsAt = "ends_at"
        case hardwareSource = "hardware_source"
        case syncText = "sync_text"
    }
}
