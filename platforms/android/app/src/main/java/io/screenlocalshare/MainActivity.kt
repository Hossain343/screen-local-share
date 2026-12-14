package io.screenlocalshare

import android.app.Activity
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import com.google.androidgamesdk.GameActivity

class MainActivity : GameActivity() {
    companion object {
        private const val REQUEST_SCREEN_CAPTURE = 4107

        init {
            System.loadLibrary("sls_mobile")
        }

        /**
         * Native entry point. ScreenCaptureService passes tightly packed RGB24.
         */
        @JvmStatic
        external fun nativeOnFrame(data: ByteArray, width: Int, height: Int)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // MediaProjection consent must be requested from a visible Activity.
        if (savedInstanceState == null) {
            requestScreenCapturePermission()
        }
    }

    private fun requestScreenCapturePermission() {
        val manager = getSystemService(MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        startActivityForResult(
            manager.createScreenCaptureIntent(),
            REQUEST_SCREEN_CAPTURE
        )
    }

    @Deprecated("MediaProjection result is handled through the Activity result callback")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)

        if (requestCode != REQUEST_SCREEN_CAPTURE) return

        if (resultCode != Activity.RESULT_OK || data == null) {
            // Receiver mode remains usable even if screen sharing permission is denied.
            return
        }

        val serviceIntent = Intent(this, ScreenCaptureService::class.java).apply {
            putExtra(ScreenCaptureService.EXTRA_RESULT_CODE, resultCode)
            putExtra(ScreenCaptureService.EXTRA_RESULT_DATA, data)
        }

        // The service immediately enters foreground before creating MediaProjection.
        startForegroundService(serviceIntent)
    }
}
