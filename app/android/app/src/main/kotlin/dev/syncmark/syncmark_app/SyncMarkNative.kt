package dev.syncmark.syncmark_app

import org.json.JSONObject

/**
 * The Rust core's lock-screen entry points (app/rust/src/jni.rs), in the same libsyncmark_ffi.so
 * that Dart loads, so both use one in-process copy of the state. Each returns the JSON reply
 * `{"live": {...} | null, "error": "..." | null}`.
 */
object SyncMarkNative {
    init {
        System.loadLibrary("syncmark_ffi")
    }

    @JvmStatic external fun view(path: String, nowUnix: Long): String
    @JvmStatic external fun turn(path: String, delta: Int, nowUnix: Long): String
    @JvmStatic external fun setPage(path: String, page: Int, nowUnix: Long): String
    @JvmStatic external fun start(path: String, nowUnix: Long): String
    @JvmStatic external fun end(path: String, nowUnix: Long): String
}

/** What the lock screen shows; see `LiveView` in app/rust/src/native.rs. */
data class LiveState(
    val active: Boolean,
    val title: String?,
    val page: Int,
    val totalPages: Int?,
    val percentage: Double?,
    val sessionStartedAt: Long?,
    val pageStartedAt: Long?,
    val endsAt: Long?,
    val pending: Int,
    /** The book's cached BookOrbit cover, shown as the large icon. */
    val coverPath: String? = null,
    /** One line on the paper page against the ebook, e.g. "In sync with the ebook". */
    val syncText: String? = null,
    /** Where the ebook is, as a paper page. */
    val ebookPage: Int? = null,
) {
    companion object {
        fun fromJson(o: JSONObject) = LiveState(
            active = o.optBoolean("active"),
            title = o.optStringOrNull("title"),
            page = o.optInt("page", 1),
            totalPages = if (o.isNull("total_pages")) null else o.optInt("total_pages"),
            percentage = if (o.isNull("percentage")) null else o.optDouble("percentage"),
            sessionStartedAt = if (o.isNull("session_started_at")) null else o.optLong("session_started_at"),
            pageStartedAt = if (o.isNull("page_started_at")) null else o.optLong("page_started_at"),
            endsAt = if (o.isNull("ends_at")) null else o.optLong("ends_at"),
            pending = o.optInt("pending"),
            coverPath = o.optStringOrNull("cover_path"),
            syncText = o.optStringOrNull("sync_text"),
            ebookPage = if (o.isNull("ebook_page")) null else o.optInt("ebook_page"),
        )

        private fun JSONObject.optStringOrNull(key: String) = if (isNull(key)) null else optString(key)
    }
}

/** A parsed reply: the state (when it could be read) and the error, if the action failed. */
data class LiveReply(val live: LiveState?, val error: String?) {
    companion object {
        fun parse(json: String): LiveReply {
            val o = JSONObject(json)
            return LiveReply(
                live = o.optJSONObject("live")?.let(LiveState::fromJson),
                error = if (o.isNull("error")) null else o.optString("error"),
            )
        }
    }
}
