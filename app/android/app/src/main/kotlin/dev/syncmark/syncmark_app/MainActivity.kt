package dev.syncmark.syncmark_app

import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        LiveReadingPlugin.instance =
            LiveReadingPlugin(this, MethodChannel(flutterEngine.dartExecutor.binaryMessenger, LiveReadingPlugin.CHANNEL))
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        LiveReadingPlugin.instance?.channel?.setMethodCallHandler(null)
        LiveReadingPlugin.instance = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        LiveReadingPlugin.instance?.onPermissionResult(requestCode)
    }
}
