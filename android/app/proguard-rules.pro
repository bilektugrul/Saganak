# The Rust core is reached through JNA, which finds these classes by reflection.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class dev.saganak.core.ffi.** { *; }
-dontwarn java.awt.**

# Saved with the open screens; an updated app must still be able to read them.
-keep class dev.saganak.MainActivity$Screen** { *; }
-keepnames class dev.saganak.ui.SettingsCategory
