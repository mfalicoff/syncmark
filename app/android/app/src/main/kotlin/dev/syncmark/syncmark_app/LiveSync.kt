package dev.syncmark.syncmark_app

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import io.flutter.FlutterInjector
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.embedding.engine.dart.DartExecutor
import io.flutter.plugin.common.MethodChannel

/**
 * Uploads lock-screen presses to BookOrbit after they are recorded. The login lives in Dart's
 * secure storage, so the upload runs in Dart: in the app's own engine when it is running,
 * otherwise in a headless engine started here on the `liveReadingSync` entrypoint
 * (lib/main.dart). A JobScheduler job waits for a network, coalesces quick presses, and retries
 * with backoff when BookOrbit cannot be reached. Presses are already saved by then, so a failed
 * or skipped upload only delays them; the app also uploads whatever is queued when opened.
 */
object LiveSync {
    private const val JOB_ID = 7002

    @Volatile var running = false
    @Volatile var again = false

    fun request(context: Context) {
        if (running) {
            again = true
            return
        }
        val job = JobInfo.Builder(JOB_ID, ComponentName(context, LiveSyncJobService::class.java))
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            // Gather a few quick presses into one upload: scheduling again replaces the pending job.
            .setMinimumLatency(3_000)
            .setBackoffCriteria(30_000, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
            .build()
        try {
            context.getSystemService(JobScheduler::class.java).schedule(job)
        } catch (e: RuntimeException) {
            // The press is saved already; it goes up with the next sync instead.
            Log.w(LiveReading.TAG, "could not schedule the upload", e)
        }
    }
}

class LiveSyncJobService : JobService() {
    private var engine: FlutterEngine? = null
    private var params: JobParameters? = null

    override fun onStartJob(params: JobParameters): Boolean {
        this.params = params
        LiveSync.running = true
        LiveSync.again = false
        val main = LiveReadingPlugin.mainChannel
        if (main != null) {
            Log.i(LiveReading.TAG, "sync: in the running app")
            main.invokeMethod("sync", null, object : MethodChannel.Result {
                override fun success(result: Any?) = finish(result)
                override fun error(code: String, message: String?, details: Any?) = finish(mapOf("retry" to true))
                override fun notImplemented() = finish(mapOf("retry" to true))
            })
        } else {
            Log.i(LiveReading.TAG, "sync: starting a background Flutter engine")
            // onStartJob must answer within seconds: load Flutter asynchronously.
            val loader = FlutterInjector.instance().flutterLoader()
            loader.startInitialization(applicationContext)
            loader.ensureInitializationCompleteAsync(applicationContext, null, Handler(Looper.getMainLooper())) {
                if (this.params != null) startHeadless()
            }
        }
        return true
    }

    private fun startHeadless() {
        val loader = FlutterInjector.instance().flutterLoader()
        val engine = FlutterEngine(applicationContext)
        MethodChannel(engine.dartExecutor.binaryMessenger, LiveReadingPlugin.CHANNEL).setMethodCallHandler { call, result ->
            when (call.method) {
                "statePath" -> result.success(LiveReading.statePath(applicationContext))
                "syncDone" -> {
                    result.success(null)
                    finish(call.arguments)
                }
                else -> result.notImplemented()
            }
        }
        this.engine = engine
        engine.dartExecutor.executeDartEntrypoint(DartExecutor.DartEntrypoint(loader.findAppBundlePath(), "liveReadingSync"))
    }

    private fun finish(result: Any?) {
        val params = this.params ?: return
        this.params = null
        val outcome = result as? Map<*, *>
        val retry = outcome?.get("retry") == true
        Log.i(LiveReading.TAG, "sync done: $outcome")
        engine?.destroy()
        engine = null
        LiveReading.refresh(applicationContext)
        LiveReadingPlugin.notifyChanged()
        LiveSync.running = false
        jobFinished(params, retry)
        if (LiveSync.again && !retry) LiveSync.request(applicationContext)
    }

    override fun onStopJob(params: JobParameters): Boolean {
        // The system wants the job gone (e.g. network lost). Anything unsent stays queued.
        this.params = null
        engine?.destroy()
        engine = null
        LiveSync.running = false
        return true
    }
}
