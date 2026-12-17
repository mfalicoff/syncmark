package dev.syncmark.syncmark_app

import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/**
 * The notification's buttons. Each press is recorded in Rust straight away with the time it
 * was tapped (saved to the state file before anything else happens, whether or not Flutter is
 * running), the notification is redrawn from the result, and an upload to BookOrbit is queued.
 */
class LiveReadingReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val now = LiveReading.nowUnix()
        val path = LiveReading.statePath(context) ?: run {
            Log.w(LiveReading.TAG, "no state path yet; open the app once")
            return
        }
        val json = when (intent.action) {
            LiveReading.ACTION_UP -> SyncMarkNative.turn(path, 1, now)
            LiveReading.ACTION_DOWN -> SyncMarkNative.turn(path, -1, now)
            LiveReading.ACTION_END -> SyncMarkNative.end(path, now)
            LiveReading.ACTION_SET_PAGE -> {
                val typed = RemoteInput.getResultsFromIntent(intent)
                    ?.getCharSequence(LiveReading.REMOTE_INPUT_PAGE)?.toString()?.trim()
                val page = typed?.toIntOrNull()
                if (page == null || page < 1) {
                    Log.w(LiveReading.TAG, "not a page number: $typed")
                    // Redraw anyway: it clears the reply box's progress spinner.
                    SyncMarkNative.view(path, now)
                } else {
                    SyncMarkNative.setPage(path, page, now)
                }
            }
            else -> return
        }
        val reply = LiveReply.parse(json)
        Log.i(LiveReading.TAG, "${intent.action} at $now -> page ${reply.live?.page} active=${reply.live?.active} error=${reply.error}")
        LiveReading.render(context, reply.live)
        LiveReadingPlugin.notifyChanged()
        if (intent.action != LiveReading.ACTION_END || (reply.live?.pending ?: 0) > 0) {
            LiveSync.request(context)
        }
    }
}
