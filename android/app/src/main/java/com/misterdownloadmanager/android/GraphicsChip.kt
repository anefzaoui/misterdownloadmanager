package com.misterdownloadmanager.android

import android.opengl.EGL14
import android.opengl.EGLConfig
import android.opengl.GLES20
import android.util.Log

/**
 * The phone's graphics chip, by its driver's own name (`GL_RENDERER`), and whether pages are drawn
 * without it from the first start on (#2736).
 *
 * On some phones Android's drawing thread waits for good inside the chip's driver while a WebView
 * page is drawn with it, and the app's main thread waits for the drawing thread: Android says MDM
 * isn't responding. Nothing inside the app can end that wait, so it must not begin. The freezes
 * known so far are on the chips in [freezes], with Android 14 and later; nobody has such a phone
 * here, so the list is what the reports name and no more. On any other chip a page is watched
 * instead ([PageLook]).
 */
object GraphicsChip {
    private val KNOWN = Regex("""^Mali-(G52|G57|G68|G615)\b""")

    /** Whether drawing pages with the chip called `name` is known to freeze an app on Android `sdk`. */
    fun freezes(name: String?, sdk: Int): Boolean = sdk >= 34 && name != null && KNOWN.containsMatchIn(name)

    /**
     * The driver's name for the chip, asked with a drawing context of one point, let go at once;
     * null when it doesn't say. Never on the main thread: it loads the driver.
     */
    fun read(): String? {
        val display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
        val version = IntArray(2)
        if (display == EGL14.EGL_NO_DISPLAY || !EGL14.eglInitialize(display, version, 0, version, 1)) return null
        // The display is the whole process's (Android's drawing, the app's own): never terminated here.
        val configs = arrayOfNulls<EGLConfig>(1)
        val count = IntArray(1)
        val wanted = intArrayOf(
            EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
            EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT,
            EGL14.EGL_NONE,
        )
        if (!EGL14.eglChooseConfig(display, wanted, 0, configs, 0, 1, count, 0) || count[0] == 0) return null
        val context = EGL14.eglCreateContext(display, configs[0], EGL14.EGL_NO_CONTEXT, intArrayOf(EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE), 0)
        val surface = EGL14.eglCreatePbufferSurface(display, configs[0], intArrayOf(EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE), 0)
        try {
            if (!EGL14.eglMakeCurrent(display, surface, surface, context)) return null
            return GLES20.glGetString(GLES20.GL_RENDERER)
        } finally {
            EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
            if (surface != EGL14.EGL_NO_SURFACE) EGL14.eglDestroySurface(display, surface)
            if (context != EGL14.EGL_NO_CONTEXT) EGL14.eglDestroyContext(display, context)
            EGL14.eglReleaseThread()
        }
    }

    /** [read], with a driver that throws taken as one that doesn't say. */
    fun ask(): String? = try {
        read()
    } catch (e: RuntimeException) {
        Log.w(Browser.TAG, "the graphics chip's name", e)
        null
    }
}
