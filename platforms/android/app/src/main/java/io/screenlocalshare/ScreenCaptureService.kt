package io.screenlocalshare

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.Image
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.util.DisplayMetrics
import android.view.WindowManager
import kotlin.math.min

class ScreenCaptureService : Service() {
    companion object {
        const val EXTRA_RESULT_CODE = "screen_capture_result_code"
        const val EXTRA_RESULT_DATA = "screen_capture_result_data"
        private const val CHANNEL_ID = "screen_capture"
        private const val NOTIFICATION_ID = 4108
        private const val MAX_W = 1280
        private const val MAX_H = 720
    }
    private var projection: MediaProjection? = null
    private var reader: ImageReader? = null
    private var display: VirtualDisplay? = null
    private var thread: HandlerThread? = null
    private var handler: Handler? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (projection != null) return START_NOT_STICKY
        createChannel()
        val notification = buildNotification()
        if (Build.VERSION.SDK_INT >= 29)
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
        else startForeground(NOTIFICATION_ID, notification)

        val code = intent?.getIntExtra(EXTRA_RESULT_CODE, 0) ?: 0
        val data = if (Build.VERSION.SDK_INT >= 33)
            intent?.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
        else {
            @Suppress("DEPRECATION")
            intent?.getParcelableExtra(EXTRA_RESULT_DATA)
        }
        if (code == 0 || data == null) { stopSelf(); return START_NOT_STICKY }
        startProjection(code, data)
        return START_NOT_STICKY
    }

    @Suppress("DEPRECATION")
    private fun startProjection(code: Int, data: Intent) {
        projection = (getSystemService(MEDIA_PROJECTION_SERVICE) as MediaProjectionManager)
            .getMediaProjection(code, data)
        thread = HandlerThread("SLS-Capture").also { it.start() }
        handler = Handler(thread!!.looper)
        val metrics = DisplayMetrics()
        (getSystemService(WINDOW_SERVICE) as WindowManager).defaultDisplay.getRealMetrics(metrics)
        val w = metrics.widthPixels.coerceAtLeast(1)
        val h = metrics.heightPixels.coerceAtLeast(1)
        val imageReader = ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 2)
        reader = imageReader
        imageReader.setOnImageAvailableListener({ src ->
            val image = src.acquireLatestImage() ?: return@setOnImageAvailableListener
            try { forward(image) } finally { image.close() }
        }, handler)
        projection!!.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() { stopSelf() }
        }, Handler(mainLooper))
        display = projection!!.createVirtualDisplay(
            "ScreenLocalShare", w, h, metrics.densityDpi,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,
            imageReader.surface, null, handler
        )
    }

    private fun forward(image: Image) {
        val plane = image.planes.firstOrNull() ?: return
        val sw = image.width
        val sh = image.height
        val stride = plane.pixelStride
        if (sw <= 0 || sh <= 0 || stride < 4) return
        val scale = min(1f, min(MAX_W.toFloat() / sw, MAX_H.toFloat() / sh))
        val w = (sw * scale).toInt().coerceAtLeast(1)
        val h = (sh * scale).toInt().coerceAtLeast(1)
        val source = plane.buffer
        val bytes = ByteArray(source.remaining())
        source.get(bytes)
        val rgb = ByteArray(w * h * 3)
        var out = 0
        for (y in 0 until h) {
            val sy = (y / scale).toInt().coerceAtMost(sh - 1)
            val row = sy * plane.rowStride
            for (x in 0 until w) {
                val sx = (x / scale).toInt().coerceAtMost(sw - 1)
                val i = row + sx * stride
                if (i + 2 >= bytes.size) return
                rgb[out++] = bytes[i]; rgb[out++] = bytes[i + 1]; rgb[out++] = bytes[i + 2]
            }
        }
        MainActivity.nativeOnFrame(rgb, w, h)
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val c = NotificationChannel(CHANNEL_ID, "Screen sharing", NotificationManager.IMPORTANCE_LOW)
            getSystemService(NotificationManager::class.java).createNotificationChannel(c)
        }
    }
    private fun buildNotification(): Notification =
        if (Build.VERSION.SDK_INT >= 26)
            Notification.Builder(this, CHANNEL_ID).setContentTitle("Screen Local Share")
                .setContentText("Screen sharing is active").setSmallIcon(android.R.drawable.ic_menu_view)
                .setOngoing(true).build()
        else {
            @Suppress("DEPRECATION")
            Notification.Builder(this).setContentTitle("Screen Local Share")
                .setContentText("Screen sharing is active").setSmallIcon(android.R.drawable.ic_menu_view)
                .setOngoing(true).build()
        }

    override fun onDestroy() {
        display?.release(); display = null
        reader?.close(); reader = null
        projection?.stop(); projection = null
        thread?.quitSafely(); thread = null; handler = null
        super.onDestroy()
    }
    override fun onBind(intent: Intent?) = null
}
