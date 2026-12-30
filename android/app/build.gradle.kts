plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

val releasedVersion = "0.9.0"

fun git(vararg args: String) = runCatching {
    providers.exec { commandLine("git", *args) }.standardOutput.asText.get().trim()
}.getOrDefault("")

/** The commit of a development build; empty for a release, which SAGANAK_RELEASE marks. */
val commit = if (System.getenv("SAGANAK_RELEASE").isNullOrEmpty()) {
    git("rev-parse", "--short", "HEAD").ifEmpty { "unknown" } + if (git("status", "--porcelain", "--untracked-files=no").isEmpty()) "" else "-dirty"
} else {
    ""
}

/** How many commits the build has behind it, which tells which of two builds is newer; 0 where git can't tell. */
val buildNumber = if (git("rev-parse", "--is-shallow-repository") == "false") git("rev-list", "--count", "HEAD").toIntOrNull() ?: 0 else 0

android {
    namespace = "dev.saganak"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.saganak"
        minSdk = 26
        targetSdk = 36
        versionCode = 18
        versionName = if (commit.isEmpty()) releasedVersion else "dev-$commit"
        buildConfigField("String", "RELEASED_VERSION", "\"$releasedVersion\"")
        buildConfigField("String", "COMMIT", "\"$commit\"")
        buildConfigField("int", "BUILD", "$buildNumber")
        if (!providers.gradleProperty("saganak.release").isPresent) ndk { abiFilters += "arm64-v8a" }
    }

    val keystore = System.getenv("SAGANAK_KEYSTORE")?.let(::file)?.takeIf { it.exists() }
    signingConfigs {
        if (keystore != null) {
            create("ci") {
                storeFile = keystore
                storePassword = System.getenv("SAGANAK_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("SAGANAK_KEY_ALIAS")
                keyPassword = System.getenv("SAGANAK_KEY_PASSWORD")
            }
        }
    }

    splits {
        abi {
            isEnable = providers.gradleProperty("saganak.release").isPresent
            reset()
            include("arm64-v8a", "armeabi-v7a", "x86_64")
            isUniversalApk = true
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName(if (keystore != null) "ci" else "debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    testOptions {
        unitTests.isIncludeAndroidResources = true
        unitTests.all {
            it.systemProperty("jna.library.path", rootDir.parentFile.resolve("target/debug").path)
            it.maxHeapSize = "2g"
            it.jvmArgs("-XX:+UseSerialGC", "-XX:TieredStopAtLevel=1")
        }
    }

    sourceSets["main"].jniLibs.directories.add(rootProject.layout.buildDirectory.dir("rust/jniLibs").get().asFile.path)
    val python = rootProject.layout.projectDirectory.dir("python/out")
    sourceSets["main"].jniLibs.directories.add(python.dir("jniLibs").asFile.path)
    sourceSets["main"].assets.directories.add(python.dir("assets").asFile.path)

    packaging {
        // ffmpeg and Python run as separate processes, so they have to be unpacked from the APK.
        jniLibs.useLegacyPackaging = true
    }

    androidResources {
        generateLocaleConfig = true
        val translated = file("src/main/res").listFiles { f -> f.resolve("strings.xml").isFile }.orEmpty().map { it.name.removePrefix("values").removePrefix("-") }
        localeFilters += translated.map { it.ifEmpty { "en" } }
    }
}

dependencies {
    implementation(project(":ui"))
    implementation(libs.androidx.sqlite.framework)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.documentfile)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons)
    implementation(libs.androidx.compose.ui.tooling.preview)
    debugImplementation(libs.androidx.compose.ui.tooling)
    implementation(libs.kotlinx.coroutines.android)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
    testImplementation(platform(libs.androidx.compose.bom))
    testImplementation(libs.androidx.compose.ui.test.junit4)
    testImplementation("${libs.jna.get()}@jar")
}

tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }.configureEach {
    dependsOn(":buildRustAndroid")
}
