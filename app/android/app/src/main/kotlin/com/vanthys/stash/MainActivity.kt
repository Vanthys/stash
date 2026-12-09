package com.vanthys.stash

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.wifi.WifiManager
import android.os.Bundle
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    // The icon Dart asked for (lib/src/core/services/app_icon.dart), applied
    // once the app is in the background: swapping launcher entries while it
    // is in front can close it.
    private var pendingIcon: String? = null

    // Held while LAN sync runs (lib/src/core/services/multicast_lock.dart):
    // without it Android drops the multicast packets mDNS uses.
    private var multicastLock: WifiManager.MulticastLock? = null

    private var shares: ShareReceiver? = null

    // Whether the launch intent is a new share: not when Android restores the
    // activity or it's reopened from recents, which deliver the old intent.
    private var launchedWithNewIntent = false

    override fun onCreate(savedInstanceState: Bundle?) {
        launchedWithNewIntent = savedInstanceState == null &&
            (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0
        super.onCreate(savedInstanceState)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        shares = ShareReceiver(this, flutterEngine.dartExecutor.binaryMessenger).also {
            if (launchedWithNewIntent) it.receive(intent)
        }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "stash/app_icon")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "setIcon" -> {
                        pendingIcon = call.arguments as? String
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
        MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "stash/multicast")
            .setMethodCallHandler { call, result ->
                when (call.method) {
                    "acquire" -> {
                        val lock = multicastLock ?: (applicationContext
                            .getSystemService(Context.WIFI_SERVICE) as WifiManager)
                            .createMulticastLock("stash-lan")
                            .apply { setReferenceCounted(false) }
                        lock.acquire()
                        multicastLock = lock
                        result.success(null)
                    }
                    "release" -> {
                        multicastLock?.release()
                        result.success(null)
                    }
                    else -> result.notImplemented()
                }
            }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        shares?.receive(intent)
    }

    override fun onDestroy() {
        multicastLock?.release()
        super.onDestroy()
    }

    override fun onStop() {
        super.onStop()
        pendingIcon?.let(::applyIcon)
        pendingIcon = null
    }

    // Enables the launcher alias for [name] (see AndroidManifest.xml) and
    // disables the others.
    private fun applyIcon(name: String) {
        val prefix = "${MainActivity::class.java.`package`!!.name}.Launcher"
        val wanted = prefix + name.replaceFirstChar { it.uppercase() }
        @Suppress("DEPRECATION") // The flags overload is the one API 24 has.
        val aliases = packageManager
            .getPackageInfo(
                packageName,
                PackageManager.GET_ACTIVITIES or PackageManager.MATCH_DISABLED_COMPONENTS,
            )
            .activities?.filter { it.name.startsWith(prefix) }.orEmpty()
        if (aliases.none { it.name == wanted }) return
        // The wanted one first, so the app always has a launcher entry.
        for (alias in aliases.sortedBy { it.name != wanted }) {
            val component = ComponentName(this, alias.name)
            val setting = packageManager.getComponentEnabledSetting(component)
            val enabled = setting == PackageManager.COMPONENT_ENABLED_STATE_ENABLED ||
                (setting == PackageManager.COMPONENT_ENABLED_STATE_DEFAULT && alias.enabled)
            val want = alias.name == wanted
            if (enabled == want) continue
            packageManager.setComponentEnabledSetting(
                component,
                if (want) {
                    PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                } else {
                    PackageManager.COMPONENT_ENABLED_STATE_DISABLED
                },
                PackageManager.DONT_KILL_APP,
            )
        }
    }
}
