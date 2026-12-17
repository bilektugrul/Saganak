import java.util.Properties

plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.jvm) apply false
    alias(libs.plugins.compose.multiplatform) apply false
    alias(libs.plugins.kotlin.multiplatform) apply false
    alias(libs.plugins.android.kotlin.multiplatform.library) apply false
}

/** The Rust workspace, one folder up. */
val rustRoot = rootDir.parentFile
val rustOut = layout.buildDirectory.dir("rust")
/** `-Psaganak.release` builds the fully optimized core for every ABI; everything else a quick one for arm64 phones. */
val releaseBuild = providers.gradleProperty("saganak.release").isPresent
val abis = if (releaseBuild) listOf("arm64-v8a", "armeabi-v7a", "x86_64") else listOf("arm64-v8a")
val rustAndroidProfile = if (releaseBuild) "android" else "android-quick"

fun ndkDir(): String? {
    System.getenv("ANDROID_NDK_HOME")?.let { return it }
    val props = Properties().apply { rootProject.file("local.properties").takeIf { it.exists() }?.inputStream()?.use(::load) }
    val sdk = props.getProperty("sdk.dir") ?: System.getenv("ANDROID_HOME") ?: return null
    return file("$sdk/ndk").listFiles()?.filter { it.isDirectory }?.maxByOrNull { it.name }?.absolutePath
}

/** The Rust core for every Android ABI: build/rust/jniLibs/<abi>/libsaganak_core.so. */
val buildRustAndroid = tasks.register<Exec>("buildRustAndroid") {
    group = "rust"
    workingDir(rustRoot)
    inputs.dir(rustRoot.resolve("crates"))
    inputs.files(rustRoot.resolve("Cargo.toml"), rustRoot.resolve("Cargo.lock"))
    outputs.dir(rustOut.map { it.dir("jniLibs") })
    inputs.property("profile", rustAndroidProfile)
    inputs.property("abis", abis)
    val jniLibs = rustOut.get().dir("jniLibs").asFile
    doFirst { jniLibs.deleteRecursively() }
    ndkDir()?.let { environment("ANDROID_NDK_HOME", it) }
    commandLine(
        listOf("cargo", "ndk") + abis.flatMap { listOf("-t", it) } +
            listOf("-P", "26", "--link-libcxx-shared", "-o", rustOut.get().dir("jniLibs").asFile.path, "build", "-p", "saganak-ffi", "--profile", rustAndroidProfile),
    )
}

/** The core and its binding generator for this computer; the bindings are read from it. */
val buildRustHost = tasks.register<Exec>("buildRustHost") {
    group = "rust"
    workingDir(rustRoot)
    inputs.dir(rustRoot.resolve("crates"))
    inputs.files(rustRoot.resolve("Cargo.toml"), rustRoot.resolve("Cargo.lock"))
    outputs.dir(rustRoot.resolve("target/debug"))
    commandLine("cargo", "build", "-p", "saganak-ffi", "--features", "bindgen")
}

/** Kotlin bindings for the core (Android builds have their symbols stripped, so a host build is read): build/rust/kotlin. */
tasks.register<Exec>("generateRustBindings") {
    group = "rust"
    dependsOn(buildRustHost)
    inputs.dir(rustRoot.resolve("crates/saganak-ffi"))
    inputs.files(rustRoot.resolve("Cargo.lock"))
    outputs.dir(rustOut.map { it.dir("kotlin") })
    val os = System.getProperty("os.name").lowercase()
    val (library, bindgen) = when {
        os.contains("win") -> "saganak_core.dll" to "uniffi-bindgen.exe"
        os.contains("mac") -> "libsaganak_core.dylib" to "uniffi-bindgen"
        else -> "libsaganak_core.so" to "uniffi-bindgen"
    }
    commandLine(
        rustRoot.resolve("target/debug/$bindgen").path,
        "generate", "--library", rustRoot.resolve("target/debug/$library").path, "--language", "kotlin", "--no-format",
        "--out-dir", rustOut.get().dir("kotlin").asFile.path,
    )
}
