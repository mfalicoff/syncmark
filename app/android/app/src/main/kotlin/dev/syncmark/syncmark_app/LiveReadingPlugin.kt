package dev.syncmark.syncmark_app

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.os.Build
import android.provider.Settings
import io.flutter.plugin.common.MethodChannel

/**
 * The `dev.syncmark/live_reading` channel between Dart and the lock-screen notification.
 *
 * Dart → native: `configure(statePath)`, `refresh()`, `requestPermission()`,
 * `openPromotionSettings()`; each answers with [status].
 * Native → Dart (app's engine only): `changed` after a lock-screen press, `sync` to upload.
 */
class LiveReadingPlugin(private val activity: Activity, val channel: MethodChannel) {
    private var pendingPermission: MethodChannel.Result? = null

    init {
        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                "configure" -> {
                    call.argument<String>("statePath")?.let { LiveReading.setStatePath(activity, it) }
                    LiveReading.refresh(activity)
                    result.success(status())
                }
                "refresh" -> {
                    LiveReading.refresh(activity)
                    result.success(status())
                }
                "requestPermission" -> requestPermission(result)
                "openPromotionSettings" -> {
                    if (Build.VERSION.SDK_INT >= 36) {
                        activity.startActivity(
                            Intent(Settings.ACTION_APP_NOTIFICATION_PROMOTION_SETTINGS)
                                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName),
                        )
                    }
                    result.success(status())
                }
                else -> result.notImplemented()
            }
        }
    }

    fun status(): Map<String, Any> = mapOf(
        "supported" to true,
        "notificationsAllowed" to LiveReading.notificationsAllowed(activity),
        "liveUpdates" to LiveReading.canPromote(activity),
    )

    private fun requestPermission(result: MethodChannel.Result) {
        if (LiveReading.notificationsAllowed(activity) || Build.VERSION.SDK_INT < 33) {
            result.success(status())
            return
        }
        pendingPermission?.success(status())
        pendingPermission = result
        activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), PERMISSION_REQUEST)
    }

    fun onPermissionResult(requestCode: Int) {
        if (requestCode != PERMISSION_REQUEST) return
        LiveReading.refresh(activity)
        pendingPermission?.success(status())
        pendingPermission = null
    }

    companion object {
        const val CHANNEL = "dev.syncmark/live_reading"
        private const val PERMISSION_REQUEST = 7003

        /** The running app's channel, while its engine is attached. */
        @Volatile var instance: LiveReadingPlugin? = null
        val mainChannel: MethodChannel? get() = instance?.channel

        /** Tell the running app that a lock-screen press changed the state. */
        fun notifyChanged() {
            instance?.channel?.invokeMethod("changed", null)
        }
    }
}
