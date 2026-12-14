# JNA, used by the UniFFI generated bindings, looks classes up reflectively
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-dontwarn java.awt.**
# Generated bindings: structures and callbacks are accessed from native code
-keep class wezterm.companion.core.** { *; }
