package com.rmsl.juce;

import android.content.Context;

/**
 * JUCE Android bootstrap entry point.
 *
 * The native Honeydew library is loaded by HoneydewActivity before this method is called.
 * JUCE registers this native method from JNI_OnLoad; do not load a separate Radiant library here.
 */
public final class Java {
    private Java() {}

    public static native void initialiseJUCE(Context appContext);
}
