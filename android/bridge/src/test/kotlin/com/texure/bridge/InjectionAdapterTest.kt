package com.texure.bridge

import android.app.Activity
import android.content.Context
import android.os.Looper
import android.view.MotionEvent
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import com.texure.bridge.injection.DefaultInjectionAdapter
import com.texure.bridge.injection.InjectionResult
import com.texure.bridge.model.Key
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class InjectionAdapterTest {

    private lateinit var activity: Activity
    private lateinit var button: Button
    private lateinit var editText: EditText
    private lateinit var adapter: DefaultInjectionAdapter

    @Before
    fun setUp() {
        activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        val layout = LinearLayout(activity)
        button = Button(activity).apply {
            text = "Button"
        }
        editText = EditText(activity).apply {
            hint = "Input"
        }
        layout.addView(button)
        layout.addView(editText)
        activity.setContentView(layout)
        layout.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        layout.layout(0, 0, 1080, 1920)

        adapter = DefaultInjectionAdapter(activity)
    }

    @Test
    fun testTapDispatchesSuccessfully() {
        var clicked = false
        button.setOnClickListener { clicked = true }

        val location = IntArray(2)
        button.getLocationOnScreen(location)
        val x = location[0] + button.width / 2f
        val y = location[1] + button.height / 2f

        val result = adapter.tap(x, y)
        assertEquals(InjectionResult.Success, result)
    }

    @Test
    fun testTextTypesIntoEditable() {
        val result = adapter.text(editText, "typed text")
        assertEquals(InjectionResult.Success, result)
        assertEquals("typed text", editText.text.toString())
    }

    @Test
    fun testKeyDispatchesSuccessfully() {
        val result = adapter.key(Key.ENTER)
        assertEquals(InjectionResult.Success, result)
    }

    @Test
    fun testClampToSafeInsetBoundsAllEdges() {
        installRecorder()
        val decor = activity.window.decorView
        val inset = DefaultInjectionAdapter.SAFE_EDGE_INSET_DP * activity.resources.displayMetrics.density

        assertEquals(inset to inset, adapter.clampToSafeInset(0f, 0f))
        assertEquals(
            (decor.width - inset) to (decor.height - inset),
            adapter.clampToSafeInset(10_000f, 10_000f)
        )
        assertEquals(500f to 600f, adapter.clampToSafeInset(500f, 600f))
    }

    @Test
    fun testClampToSafeInsetStaysInsideTinyDecor() {
        val decor = activity.window.decorView
        decor.measure(
            View.MeasureSpec.makeMeasureSpec(8, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(8, View.MeasureSpec.EXACTLY)
        )
        decor.layout(0, 0, 8, 8)

        val (x, y) = adapter.clampToSafeInset(4f, 4f)

        assertTrue("x=$x must stay inside a width-8 decor", x in 0f..8f)
        assertTrue("y=$y must stay inside a height-8 decor", y in 0f..8f)
    }

    @Test
    fun testTapDispatchesClampedCoordinates() {
        val recorder = installRecorder()
        val decor = activity.window.decorView
        val inset = DefaultInjectionAdapter.SAFE_EDGE_INSET_DP * activity.resources.displayMetrics.density

        val result = adapter.tap(10_000f, 500f)

        assertEquals(InjectionResult.Success, result)
        val event = recorder.lastEvent
        assertNotNull("Expected the clamped touch to reach the recorder view", event)
        assertTrue(
            "x=${event!!.x} must be clamped to <= ${decor.width - inset}",
            event.x <= decor.width - inset + 0.5f
        )
        // y is unchanged by clamping; the decor may offset it by system bars.
        assertTrue("y=${event.y} must not exceed the requested 500", event.y <= 500f)
    }

    @Test
    fun testTapFallsBackToDispatchTouchEventWhenPointerSyncRejected() {
        val recorder = installRecorder()
        val rejecting = DefaultInjectionAdapter(
            { activity },
            pointerSync = { throw SecurityException("OEM touch interception") }
        )

        val executor = Executors.newSingleThreadExecutor()
        try {
            val future = executor.submit<InjectionResult> { rejecting.tap(200f, 200f) }
            while (!future.isDone) {
                shadowOf(Looper.getMainLooper()).idle()
                Thread.sleep(10)
            }
            assertEquals(InjectionResult.Success, future.get(100, TimeUnit.MILLISECONDS))
            assertNotNull("dispatchTouchEvent fallback must deliver the touch", recorder.lastEvent)
        } finally {
            executor.shutdown()
        }
    }

    private fun installRecorder(): RecordingView {
        val recorder = RecordingView(activity)
        activity.setContentView(recorder)
        val decor = activity.window.decorView
        decor.measure(
            View.MeasureSpec.makeMeasureSpec(1080, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(1920, View.MeasureSpec.EXACTLY)
        )
        decor.layout(0, 0, 1080, 1920)
        return recorder
    }

    private class RecordingView(context: Context) : View(context) {
        var lastEvent: MotionEvent? = null

        override fun onTouchEvent(event: MotionEvent): Boolean {
            lastEvent?.recycle()
            lastEvent = MotionEvent.obtain(event)
            return true
        }
    }
}
