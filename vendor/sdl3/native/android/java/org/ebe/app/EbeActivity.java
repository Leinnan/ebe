package org.ebe.app;

import org.libsdl.app.SDLActivity;

/**
 * The activity of an app written in Ebe: SDL's, with the program as the one library it
 * loads. The program was linked with SDL in it, and starts in `ebe_android_main`
 * (vendor/sdl3/native/shim/android.c), which calls its `main`.
 */
public class EbeActivity extends SDLActivity {
    @Override
    protected String[] getLibraries() {
        return new String[] { "main" };
    }

    @Override
    protected String getMainFunction() {
        return "ebe_android_main";
    }

    /**
     * SDL chooses the orientations from the window's shape, which would let a resizable
     * window turn every way and undo `orientations` of `[metadata]`. Those are in the
     * manifest, so they stand unless the program names others (`SDL_HINT_ORIENTATIONS`).
     */
    @Override
    public void setOrientationBis(int w, int h, boolean resizable, String hint) {
        if (hint == null || hint.length() == 0) {
            try {
                int declared = getPackageManager().getActivityInfo(getComponentName(), 0).screenOrientation;
                if (declared != android.content.pm.ActivityInfo.SCREEN_ORIENTATION_FULL_USER
                        && declared != android.content.pm.ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED) {
                    return;
                }
            } catch (android.content.pm.PackageManager.NameNotFoundException e) {
                // SDL's choice, then
            }
        }
        super.setOrientationBis(w, h, resizable, hint);
    }

    /** What `ebe run --target android -- ..` passes: `am start --es arg0 .. --es arg1 ..`. */
    @Override
    protected String[] getArguments() {
        java.util.ArrayList<String> arguments = new java.util.ArrayList<String>();
        for (;;) {
            String argument = getIntent().getStringExtra("arg" + arguments.size());
            if (argument == null) {
                break;
            }
            arguments.add(argument);
        }
        return arguments.toArray(new String[0]);
    }

    /**
     * SDL's surface, which tells the program what of the window the system covers. SDL
     * counts the bars, the camera cutout and the strips where the system's gestures begin.
     * A window that covers the display (`SDL_SetWindowFullscreen`) has its bars hidden and
     * its gestures waiting for a first swipe, so there only the cutout covers anything.
     */
    static class Surface extends org.libsdl.app.SDLSurface {
        Surface(android.content.Context context) {
            super(context);
        }

        @Override
        public android.view.WindowInsets onApplyWindowInsets(android.view.View view, android.view.WindowInsets insets) {
            android.view.WindowInsets told = super.onApplyWindowInsets(view, insets);
            if (android.os.Build.VERSION.SDK_INT >= 30 && SDLActivity.mFullscreenModeActive) {
                android.graphics.Insets cutout = insets.getInsets(android.view.WindowInsets.Type.displayCutout());
                SDLActivity.onNativeInsetsChanged(cutout.left, cutout.right, cutout.top, cutout.bottom);
            }
            return told;
        }
    }

    @Override
    protected org.libsdl.app.SDLSurface createSDLSurface(android.content.Context context) {
        return new Surface(context);
    }

    /**
     * A short tap of the motor: 0 light, 1 medium, 2 heavy (`sdl3::haptic`). Needs the
     * VIBRATE permission; without it, or without a motor, nothing happens.
     */
    public void ebeHaptic(int strength) {
        try {
            android.os.Vibrator vibrator = (android.os.Vibrator) getSystemService(VIBRATOR_SERVICE);
            if (vibrator == null || !vibrator.hasVibrator()) {
                return;
            }
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                int effect = strength <= 0 ? android.os.VibrationEffect.EFFECT_TICK
                    : strength == 1 ? android.os.VibrationEffect.EFFECT_CLICK : android.os.VibrationEffect.EFFECT_HEAVY_CLICK;
                vibrator.vibrate(android.os.VibrationEffect.createPredefined(effect));
            } else {
                vibrator.vibrate(strength <= 0 ? 10 : strength == 1 ? 20 : 40);
            }
        } catch (Exception e) {
            // no permission
        }
    }

    private android.net.wifi.WifiManager.MulticastLock multicast;

    /**
     * Takes or gives back the Wi-Fi's multicast lock (`sdl3::receive_broadcasts`). Needs
     * the CHANGE_WIFI_MULTICAST_STATE permission; without it, nothing happens.
     */
    public void ebeMulticastLock(boolean held) {
        try {
            if (multicast == null) {
                android.net.wifi.WifiManager wifi =
                    (android.net.wifi.WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
                if (wifi == null) {
                    return;
                }
                multicast = wifi.createMulticastLock("ebe");
                multicast.setReferenceCounted(false);
            }
            if (held) {
                multicast.acquire();
            } else if (multicast.isHeld()) {
                multicast.release();
            }
        } catch (Exception e) {
            // no permission
        }
    }

    /**
     * The system's accessibility settings (`sdl3::accessibility`): bit 1 animations are
     * off, 4 text is bold, 8 a screen reader explores by touch.
     */
    public int ebeAccessibility() {
        int flags = 0;
        try {
            float animations = android.provider.Settings.Global.getFloat(
                getContentResolver(), android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1.0f);
            if (animations == 0.0f) {
                flags |= 1;
            }
            if (android.os.Build.VERSION.SDK_INT >= 31 && getResources().getConfiguration().fontWeightAdjustment > 0) {
                flags |= 4;
            }
            android.view.accessibility.AccessibilityManager manager =
                (android.view.accessibility.AccessibilityManager) getSystemService(ACCESSIBILITY_SERVICE);
            if (manager != null && manager.isTouchExplorationEnabled()) {
                flags |= 8;
            }
        } catch (Exception e) {
            // told as nothing set
        }
        return flags;
    }

    /** How much bigger than usual the user asked for text to be: 1 as usual. */
    public float ebeFontScale() {
        return getResources().getConfiguration().fontScale;
    }

    @Override
    protected void main() {
        // where a program keeps its files, which an app's process is not told
        String files = getFilesDir().getAbsolutePath();
        String cache = getCacheDir().getAbsolutePath();
        nativeSetenv("HOME", files);
        nativeSetenv("XDG_CACHE_HOME", cache);
        nativeSetenv("TMPDIR", cache);
        // the app's package, whose `assets/` hold the program's resources
        nativeSetenv("EBE_APK", getApplicationInfo().sourceDir);
        // the program's `main`; the process exits when it returns
        super.main();
        finish();
        System.exit(0);
    }
}
