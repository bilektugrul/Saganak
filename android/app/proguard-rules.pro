# The Rust core is reached through JNA, which finds these classes by reflection.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keep class dev.saganak.core.ffi.** { *; }
-dontwarn java.awt.**
