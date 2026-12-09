-dontwarn okhttp3.internal.platform.**
-dontwarn org.bouncycastle.**
-dontwarn org.conscrypt.**
-dontwarn org.openjsse.**

# R8'in metot birleştirmesi OkHttp'nin alan adı çözümlemesini (toCanonicalHost) binlerce komutluk tek
# metoda gömüyor; bazı ART JIT sürümleri bu metodu derlerken bozuk kod üretip SIGSEGV ile çöküyor.
-dontoptimize
