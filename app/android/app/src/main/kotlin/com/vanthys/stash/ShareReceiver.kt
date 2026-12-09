package com.vanthys.stash

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.OpenableColumns
import android.util.Log
import io.flutter.plugin.common.BinaryMessenger
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.util.UUID
import java.util.concurrent.Executors

// Receives ACTION_SEND and ACTION_SEND_MULTIPLE (see AndroidManifest.xml) and
// hands them to lib/src/core/services/share_intent_service.dart.
//
// Shared files are copied into the cache, because content URIs only stay
// readable while this activity holds the grant. Shares queue up here until
// Dart takes them, so none get lost while the app is still starting.
class ShareReceiver(private val context: Context, messenger: BinaryMessenger) {
    private val channel = MethodChannel(messenger, "stash/share")
    private val copier = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())

    // Shares ready for Dart, oldest first. Main thread only.
    private val ready = mutableListOf<Map<String, Any?>>()

    // Shares still being copied. Dart waits for them before saying there
    // was no share at launch.
    private var copying = 0
    private val waiting = mutableListOf<() -> Unit>()

    init {
        channel.setMethodCallHandler { call, result ->
            when (call.method) {
                // The queued shares, without removing them: for the preview
                // while the stash opens.
                "peek" -> whenCopied { result.success(ready.toList()) }
                "take" -> whenCopied {
                    result.success(ready.toList())
                    ready.clear()
                }
                // Dart is done with these files.
                "release" -> {
                    (call.arguments as? String)?.let { dir ->
                        copier.execute { File(dir).deleteRecursively() }
                    }
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
        // Left over from shares that never got saved, e.g. the app was
        // killed mid-save. Nothing else lives there.
        copier.execute { sharesDir().listFiles()?.forEach { it.deleteRecursively() } }
    }

    fun receive(intent: Intent?) {
        intent ?: return
        val multiple = when (intent.action) {
            Intent.ACTION_SEND -> false
            Intent.ACTION_SEND_MULTIPLE -> true
            else -> return
        }
        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        val uris = streams(intent, multiple)
        if (text.isNullOrEmpty() && uris.isEmpty()) return
        val type = intent.type
        copying++
        copier.execute {
            val dir = File(sharesDir(), UUID.randomUUID().toString())
            val files = uris.mapIndexedNotNull { i, uri -> copy(uri, dir, i, type) }
            main.post {
                copying--
                if (!text.isNullOrEmpty() || files.isNotEmpty()) {
                    ready += mapOf("text" to text, "files" to files, "dir" to dir.path)
                    channel.invokeMethod("available", null)
                } else {
                    copier.execute { dir.deleteRecursively() }
                }
                if (copying == 0) {
                    val answers = waiting.toList()
                    waiting.clear()
                    answers.forEach { it() }
                }
            }
        }
    }

    // Runs [answer] once nothing is being copied.
    private fun whenCopied(answer: () -> Unit) {
        if (copying == 0) answer() else waiting += answer
    }

    private fun sharesDir() = File(context.cacheDir, "shares")

    @Suppress("DEPRECATION") // The typed overloads need API 33.
    private fun streams(intent: Intent, multiple: Boolean): List<Uri> =
        if (multiple) {
            if (Build.VERSION.SDK_INT >= 33) {
                intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
            } else {
                intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)
            }.orEmpty().filterNotNull()
        } else {
            listOfNotNull(
                if (Build.VERSION.SDK_INT >= 33) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
                },
            )
        }

    // Copies one shared file. Each goes in its own folder, so two files with
    // the same name don't overwrite each other.
    private fun copy(uri: Uri, dir: File, index: Int, sharedType: String?): Map<String, Any?>? =
        try {
            val name = displayName(uri)
            val target = File(File(dir, index.toString()).apply { mkdirs() }, name)
            if (!isForeign(uri)) return null
            val input = context.contentResolver.openInputStream(uri) ?: return null
            input.use { source -> target.outputStream().use { source.copyTo(it) } }
            val mimeType = context.contentResolver.getType(uri)
                ?: sharedType?.takeUnless { it.endsWith("/*") }
            mapOf("path" to target.path, "name" to name, "mimeType" to mimeType)
        } catch (e: Exception) {
            Log.w("ShareReceiver", "couldn't copy a shared file", e)
            null
        }

    // Only content from other apps. A file:// URI or one of our own
    // providers would let any app have Stash copy its private files into an
    // item, which then syncs.
    private fun isForeign(uri: Uri): Boolean {
        if (uri.scheme != "content") return false
        val authority = uri.authority ?: return false
        return authority !in ownAuthorities
    }

    // Asking for other apps' providers would depend on package visibility,
    // so this checks ours instead.
    private val ownAuthorities: Set<String> by lazy {
        @Suppress("DEPRECATION") // The flags overload is the one API 24 has.
        context.packageManager
            .getPackageInfo(context.packageName, PackageManager.GET_PROVIDERS)
            .providers.orEmpty()
            .flatMap { it.authority.orEmpty().split(';') }
            .toSet()
    }

    private fun displayName(uri: Uri): String {
        val fromProvider = try {
            context.contentResolver
                .query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null }
        } catch (e: Exception) {
            null
        }
        // Strip anything path-like a provider might put in the name.
        val name = (fromProvider ?: uri.lastPathSegment ?: "")
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .trim()
        return name.takeUnless { it.isEmpty() || it == "." || it == ".." } ?: "shared file"
    }
}
