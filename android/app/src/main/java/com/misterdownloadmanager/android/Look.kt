package com.misterdownloadmanager.android

import android.app.Activity
import android.content.Context
import android.content.res.Configuration
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.os.Build
import android.util.Log
import android.view.ContextThemeWrapper
import androidx.annotation.RequiresApi

/**
 * The look chosen on Settings → Look (crates/app/src/phonelook.rs: the phone's colours, pure
 * black), for what Android draws and not the app: the launch screen, the window under the app's
 * page, the time picker. The app says it when it changes; it is kept for the next start, whose
 * launch screen comes before the app. MDM's own look changes nothing here: the themes' colours
 * (`mdm_tokens.xml`) are its.
 */
object Look {
    /** Which look, by the app's name for it; its launch screen's theme and the picker's. */
    enum class Kind(val word: String, val launch: Int, val picker: Int) {
        BLACK("black", R.style.Theme_Mdm_Starting_Black, R.style.Theme_Mdm_TimePicker),
        PHONE("phone", R.style.Theme_Mdm_Starting_Phone, R.style.Theme_Mdm_TimePicker_Phone),
        PHONE_BLACK("phone-black", R.style.Theme_Mdm_Starting_PhoneBlack, R.style.Theme_Mdm_TimePicker_Phone),
    }

    /** A look, with the page's and a dialog's colours, light and dark. */
    data class Chosen(val kind: Kind, val pageLight: Int, val pageDark: Int, val sheetLight: Int, val sheetDark: Int) {
        fun page(dark: Boolean) = if (dark) pageDark else pageLight
        fun sheet(dark: Boolean) = if (dark) sheetDark else sheetLight
    }

    /** `phonelook::Look::word`: a kind and four `#rrggbb`; null for MDM's own look (`mdm`). */
    fun read(word: String?): Chosen? {
        val parts = word?.split(';') ?: return null
        val kind = Kind.values().firstOrNull { it.word == parts[0] } ?: return null
        val colors = parts.drop(1).map { color(it) ?: return null }
        if (colors.size != 4) return null
        return Chosen(kind, colors[0], colors[1], colors[2], colors[3])
    }

    /** `#rrggbb`, opaque; null for anything else. */
    fun color(hex: String): Int? {
        if (hex.length != 7 || hex[0] != '#') return null
        return hex.substring(1).toLongOrNull(16)?.let { (it or 0xFF000000L).toInt() }
    }

    private fun kept(context: Context) = context.getSharedPreferences("mdm-look", Context.MODE_PRIVATE)

    private fun now(context: Context): Chosen? = read(kept(context).getString("look", null))

    private fun night(configuration: Configuration) =
        (configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

    /** Whether the app's page is dark now, as it last said ([MainActivity.barsFor]); null: not yet. */
    @Volatile
    var pageDark: Boolean? = null

    /** The window under the app's page, in the page's colour (a start: before the first frame). */
    fun window(activity: Activity) {
        val look = now(activity) ?: return
        val dark = pageDark ?: night(activity.resources.configuration)
        activity.window.setBackgroundDrawable(ColorDrawable(look.page(dark)))
    }

    /** The app's look is `word` now: kept, and the window's and the next launch screen's. */
    fun set(activity: Activity, word: String) {
        val prefs = kept(activity)
        // A phone that never left MDM's own look is left as it is.
        if ((prefs.getString("look", null) ?: "mdm") == word) return
        prefs.edit().putString("look", word).apply()
        activity.runOnUiThread {
            val look = read(word)
            if (look == null) activity.window.setBackgroundDrawableResource(R.color.mdm_page) else window(activity)
            // Android 12 and later keep a launch screen's theme for the app's next start; an
            // older one shows the theme the manifest names, always MDM's own.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                activity.splashScreen.setSplashScreenTheme(look?.kind?.launch ?: R.style.Theme_Mdm_Starting)
            }
        }
    }

    /** The theme Android's time picker is made with: MDM's own, or the look's. */
    fun pickerTheme(activity: Activity): Int = now(activity)?.kind?.picker ?: R.style.Theme_Mdm_TimePicker

    /** Where it is made: in a look, light or dark as the app's page is. */
    fun pickerContext(activity: Activity): Context {
        val dark = pageDark
        if (now(activity) == null || dark == null) return activity
        return ContextThemeWrapper(activity, pickerTheme(activity)).apply {
            val mode = if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
            // Only the mode: an empty configuration leaves everything else as the activity has it.
            applyOverrideConfiguration(Configuration().apply { uiMode = mode })
        }
    }

    /** The picker's face in the look's dialog colour, shaped as `picker_back.xml`; null: the theme's own. */
    fun pickerFace(activity: Activity): InsetDrawable? {
        val look = now(activity) ?: return null
        val dp = activity.resources.displayMetrics.density
        val face = GradientDrawable().apply {
            setColor(look.sheet(pageDark ?: night(activity.resources.configuration)))
            cornerRadius = 28 * dp
        }
        return InsetDrawable(face, (16 * dp).toInt())
    }

    /**
     * The palettes Android makes from the wallpaper (Android 12 and later), as
     * `phonelook::System::parse` reads them; null before.
     */
    fun colors(context: Context): String? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return null
        return try {
            PALETTES.joinToString(",") { "%06X".format(java.util.Locale.ROOT, context.getColor(it) and 0xFFFFFF) }
        } catch (e: android.content.res.Resources.NotFoundException) {
            Log.w("mdm", "the phone's colours", e)
            null
        }
    }

    /** accent1, accent2, neutral1 and neutral2, each from white (0) to black (1000). */
    @get:RequiresApi(Build.VERSION_CODES.S)
    private val PALETTES: IntArray
        get() = intArrayOf(
            android.R.color.system_accent1_0,
            android.R.color.system_accent1_10,
            android.R.color.system_accent1_50,
            android.R.color.system_accent1_100,
            android.R.color.system_accent1_200,
            android.R.color.system_accent1_300,
            android.R.color.system_accent1_400,
            android.R.color.system_accent1_500,
            android.R.color.system_accent1_600,
            android.R.color.system_accent1_700,
            android.R.color.system_accent1_800,
            android.R.color.system_accent1_900,
            android.R.color.system_accent1_1000,
            android.R.color.system_accent2_0,
            android.R.color.system_accent2_10,
            android.R.color.system_accent2_50,
            android.R.color.system_accent2_100,
            android.R.color.system_accent2_200,
            android.R.color.system_accent2_300,
            android.R.color.system_accent2_400,
            android.R.color.system_accent2_500,
            android.R.color.system_accent2_600,
            android.R.color.system_accent2_700,
            android.R.color.system_accent2_800,
            android.R.color.system_accent2_900,
            android.R.color.system_accent2_1000,
            android.R.color.system_neutral1_0,
            android.R.color.system_neutral1_10,
            android.R.color.system_neutral1_50,
            android.R.color.system_neutral1_100,
            android.R.color.system_neutral1_200,
            android.R.color.system_neutral1_300,
            android.R.color.system_neutral1_400,
            android.R.color.system_neutral1_500,
            android.R.color.system_neutral1_600,
            android.R.color.system_neutral1_700,
            android.R.color.system_neutral1_800,
            android.R.color.system_neutral1_900,
            android.R.color.system_neutral1_1000,
            android.R.color.system_neutral2_0,
            android.R.color.system_neutral2_10,
            android.R.color.system_neutral2_50,
            android.R.color.system_neutral2_100,
            android.R.color.system_neutral2_200,
            android.R.color.system_neutral2_300,
            android.R.color.system_neutral2_400,
            android.R.color.system_neutral2_500,
            android.R.color.system_neutral2_600,
            android.R.color.system_neutral2_700,
            android.R.color.system_neutral2_800,
            android.R.color.system_neutral2_900,
            android.R.color.system_neutral2_1000,
        )
}
