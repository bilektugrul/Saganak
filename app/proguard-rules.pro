-dontwarn okhttp3.internal.platform.**
-dontwarn org.bouncycastle.**
-dontwarn org.conscrypt.**
-dontwarn org.openjsse.**

# R8's method merging inlines OkHttp's host name parsing (toCanonicalHost) into a single method thousands of
# instructions long; some ART JIT versions produce broken code compiling it and crash with SIGSEGV.
-dontoptimize
