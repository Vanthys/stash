package com.vanthys.stash

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.util.Log

// What the launcher aliases in AndroidManifest.xml start. Android removes a
// task when the alias it was started from is disabled, so the app gets a task
// started from MainActivity itself.
class ForwardActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val grants = intent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION
        val forward = Intent(intent)
            .setClass(this, MainActivity::class.java)
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or grants)
        try {
            startActivity(forward)
        } catch (e: SecurityException) {
            // A share with a URI its sender had no right to pass on.
            Log.w("ForwardActivity", "couldn't forward a share", e)
            startActivity(
                Intent(this, MainActivity::class.java)
                    .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
        }
        finish()
    }
}
