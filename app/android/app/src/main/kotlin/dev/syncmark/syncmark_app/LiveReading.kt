package dev.syncmark.syncmark_app

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.util.Log

/**
 * The lock-screen reading controller on Android: an ongoing notification with − / + and a
 * "Go to page" text box (RemoteInput), and a chronometer for the session. On Android 16 (API 36)
 * it asks to be promoted to a Live Update (status-bar chip, top of the lock screen) with a
 * ProgressStyle bar; older versions show the same notification without promotion.
 *
 * Every change goes through Rust first ([SyncMarkNative]) and the notification is redrawn from
 * what Rust returns, so it always shows the saved state.
 */
object LiveReading {
    const val TAG = "SyncMarkLive"
    private const val CHANNEL = "reading"
    private const val NOTIFICATION_ID = 7001
    private const val PREFS = "syncmark_live"
    private const val KEY_STATE_PATH = "state_path"

    const val ACTION_UP = "dev.syncmark.live.UP"
    const val ACTION_DOWN = "dev.syncmark.live.DOWN"
    const val ACTION_SET_PAGE = "dev.syncmark.live.SET_PAGE"
    const val ACTION_END = "dev.syncmark.live.END"
    const val REMOTE_INPUT_PAGE = "page"
    private const val EXTRA_REQUEST_PROMOTED_ONGOING = "android.requestPromotedOngoing"
    /** Palette.violet in lib/theme.dart: the ebook's position. */
    private const val EBOOK_VIOLET = 0xFF9B8CFF.toInt()

    /** Dart tells us where the state file is; kept so actions work when Flutter is not running. */
    fun setStatePath(context: Context, path: String) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY_STATE_PATH, path).apply()
    }

    fun statePath(context: Context): String? =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY_STATE_PATH, null)

    fun nowUnix(): Long = System.currentTimeMillis() / 1000

    fun notificationsAllowed(context: Context): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    /** Android 16+: whether the user lets this app post Live Updates. */
    fun canPromote(context: Context): Boolean =
        Build.VERSION.SDK_INT >= 36 && manager(context).canPostPromotedNotifications()

    /** Read the state from Rust and show, update or remove the notification. */
    fun refresh(context: Context): LiveState? {
        val path = statePath(context) ?: return null
        val reply = LiveReply.parse(SyncMarkNative.view(path, nowUnix()))
        reply.error?.let { Log.w(TAG, "view: $it") }
        render(context, reply.live)
        return reply.live
    }

    fun render(context: Context, live: LiveState?) {
        val nm = manager(context)
        if (live == null || !live.active) {
            nm.cancel(NOTIFICATION_ID)
            return
        }
        if (!notificationsAllowed(context)) {
            Log.i(TAG, "notifications not allowed; session runs without the lock-screen controller")
            return
        }
        ensureChannel(context)
        nm.notify(NOTIFICATION_ID, build(context, live))
    }

    private fun manager(context: Context) = context.getSystemService(NotificationManager::class.java)

    private fun ensureChannel(context: Context) {
        val channel = NotificationChannel(CHANNEL, "Reading session", NotificationManager.IMPORTANCE_DEFAULT).apply {
            description = "Page buttons and the reading timer while you read with the phone as bookmark"
            setSound(null, null)
            enableVibration(false)
            setShowBadge(false)
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        }
        manager(context).createNotificationChannel(channel)
    }

    private fun build(context: Context, live: LiveState): Notification {
        val title = live.title ?: "SyncMark"
        val total = live.totalPages
        val percent = live.percentage?.let { " · ${(it * 100).toInt()}%" } ?: ""
        val pageText = if (total != null) "Page ${live.page} of $total$percent" else "Page ${live.page}"
        // Where the page stands against the ebook says more than a queue count; fall back to that.
        val pendingText = live.syncText?.let { " · $it" } ?: if (live.pending > 0) " · ${live.pending} to sync" else ""
        val now = nowUnix()

        val builder = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_bookmark)
            .setContentTitle(title)
            .setContentText(pageText + pendingText)
            .setSubText("Reading")
            .setCategory(Notification.CATEGORY_PROGRESS)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setContentIntent(openApp(context))
            .setDeleteIntent(broadcast(context, ACTION_END, 4))
            // The session timer ticks by itself; no updates needed.
            .setShowWhen(true)
            .setUsesChronometer(true)
            .setWhen((live.sessionStartedAt ?: now) * 1000)
            .addAction(action(context, "−", ACTION_DOWN, 1))
            .addAction(action(context, "+", ACTION_UP, 2))
            .addAction(pageAction(context))
        live.coverPath?.let { BitmapFactory.decodeFile(it) }?.let { builder.setLargeIcon(it) }
        // Gone when the session lapses (the reading policy's max gap without a press).
        live.endsAt?.let { builder.setTimeoutAfter(((it - now).coerceAtLeast(1)) * 1000) }

        if (Build.VERSION.SDK_INT >= 36) {
            // Ask for a Live Update. API 36 has no builder method for it yet (36.1 / androidx
            // NotificationCompat.setRequestPromotedOngoing set this same extra).
            builder.addExtras(Bundle().apply { putBoolean(EXTRA_REQUEST_PROMOTED_ONGOING, true) })
            builder.setShortCriticalText("p. ${live.page}")
            if (total != null && total > 0) {
                val style = Notification.ProgressStyle()
                    .setStyledByProgress(true)
                    .setProgressSegments(listOf(Notification.ProgressStyle.Segment(total)))
                    .setProgress(live.page.coerceIn(0, total))
                // The ebook's place, in the app's violet, when it is somewhere else.
                live.ebookPage?.takeIf { it != live.page && it in 1..total }?.let {
                    style.setProgressPoints(listOf(Notification.ProgressStyle.Point(it).setColor(EBOOK_VIOLET)))
                }
                builder.setStyle(style)
            }
        } else if (total != null && total > 0) {
            builder.setProgress(total, live.page.coerceIn(0, total), false)
        }
        return builder.build()
    }

    private fun openApp(context: Context): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun broadcast(context: Context, action: String, requestCode: Int, mutable: Boolean = false): PendingIntent {
        val intent = Intent(context, LiveReadingReceiver::class.java).setAction(action)
        val mutability = if (mutable) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE
        return PendingIntent.getBroadcast(context, requestCode, intent, mutability or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun action(context: Context, label: String, action: String, requestCode: Int) =
        Notification.Action.Builder(null as Icon?, label, broadcast(context, action, requestCode)).build()

    private fun pageAction(context: Context): Notification.Action {
        val input = RemoteInput.Builder(REMOTE_INPUT_PAGE).setLabel("Page number").build()
        // RemoteInput fills in the intent, so it must be mutable.
        return Notification.Action.Builder(null as Icon?, "Go to page", broadcast(context, ACTION_SET_PAGE, 3, mutable = true))
            .addRemoteInput(input)
            .build()
    }
}
