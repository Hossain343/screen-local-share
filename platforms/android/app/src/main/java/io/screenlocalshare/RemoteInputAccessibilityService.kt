package io.screenlocalshare

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Handler
import android.os.Looper
import android.util.DisplayMetrics
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import kotlin.math.max

/**
 * Optional remote touch bridge. The device owner must enable it manually
 * in Settings > Accessibility before remote gestures can be injected.
 */
class RemoteInputAccessibilityService : AccessibilityService() {
    companion object {
        @Volatile private var active: RemoteInputAccessibilityService? = null
        @JvmStatic fun pointerDown(x: Float, y: Float) { active?.post { begin(x, y) } }
        @JvmStatic fun pointerMove(x: Float, y: Float) { active?.post { move(x, y) } }
        @JvmStatic fun pointerUp(x: Float, y: Float) { active?.post { up(x, y) } }
        @JvmStatic fun scrollAt(x: Float, y: Float, dx: Float, dy: Float) {
            active?.post { scroll(x, y, dx, dy) }
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private var stroke: GestureDescription.StrokeDescription? = null
    private var lastX = 0f
    private var lastY = 0f
    private var queuedPoint: Pair<Float, Float>? = null
    private var queuedUp = false
    private var busy = false

    private fun post(block: RemoteInputAccessibilityService.() -> Unit) { main.post { block(this) } }

    override fun onServiceConnected() { super.onServiceConnected(); active = this }
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit
    override fun onInterrupt() { stroke = null; queuedPoint = null; queuedUp = false; busy = false }
    override fun onDestroy() { if (active === this) active = null; onInterrupt(); super.onDestroy() }

    private fun point(nx: Float, ny: Float): Pair<Float, Float> {
        val dm = DisplayMetrics()
        @Suppress("DEPRECATION")
        (getSystemService(WINDOW_SERVICE) as WindowManager).defaultDisplay.getRealMetrics(dm)
        return (nx.coerceIn(0f, 1f) * max(1, dm.widthPixels - 1)) to
            (ny.coerceIn(0f, 1f) * max(1, dm.heightPixels - 1))
    }

    private fun begin(nx: Float, ny: Float) {
        val (x, y) = point(nx, ny)
        stroke = null; queuedPoint = null; queuedUp = false; busy = true
        val path = Path().apply { moveTo(x, y) }
        val first = GestureDescription.StrokeDescription(path, 0, 16, true)
        val accepted = dispatchGesture(
            GestureDescription.Builder().addStroke(first).build(),
            object : GestureResultCallback() {
                override fun onCompleted(g: GestureDescription?) {
                    stroke = first; lastX = x; lastY = y; busy = false; dispatchNext()
                }
                override fun onCancelled(g: GestureDescription?) { onInterrupt() }
            }, main
        )
        if (!accepted) onInterrupt()
    }

    private fun move(nx: Float, ny: Float) { queuedPoint = point(nx, ny); dispatchNext() }
    private fun up(nx: Float, ny: Float) { queuedPoint = point(nx, ny); queuedUp = true; dispatchNext() }

    // Only the newest pending move is retained, preventing latency from building
    // up when pointer events arrive faster than Android can dispatch gestures.
    private fun dispatchNext() {
        if (busy) return
        val previous = stroke ?: return
        val nextPoint = queuedPoint
        val finish = nextPoint == null && queuedUp
        if (nextPoint == null && !finish) return
        val p = nextPoint ?: (lastX to lastY)
        queuedPoint = null
        if (finish) queuedUp = false

        val path = Path().apply { moveTo(lastX, lastY); lineTo(p.first, p.second) }
        val next = try { previous.continueStroke(path, 0, 16, !finish) }
            catch (_: IllegalArgumentException) { onInterrupt(); return }

        busy = true
        val accepted = dispatchGesture(
            GestureDescription.Builder().addStroke(next).build(),
            object : GestureResultCallback() {
                override fun onCompleted(g: GestureDescription?) {
                    lastX = p.first; lastY = p.second
                    stroke = if (finish) null else next
                    busy = false
                    if (finish) { queuedPoint = null; queuedUp = false } else dispatchNext()
                }
                override fun onCancelled(g: GestureDescription?) { onInterrupt() }
            }, main
        )
        if (!accepted) onInterrupt()
    }

    private fun scroll(nx: Float, ny: Float, dx: Float, dy: Float) {
        val (x, y) = point(nx, ny)
        val path = Path().apply {
            moveTo(x, y)
            lineTo(x + dx.coerceIn(-1f, 1f) * 180f, y + dy.coerceIn(-1f, 1f) * 180f)
        }
        val s = GestureDescription.StrokeDescription(path, 0, 180)
        dispatchGesture(GestureDescription.Builder().addStroke(s).build(), null, main)
    }
}
