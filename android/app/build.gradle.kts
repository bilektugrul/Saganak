plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "dev.saganak"
    compileSdk = 37

    defaultConfig {
        applicationId = "dev.saganak"
        minSdk = 26
        targetSdk = 36
        versionCode = 12
        versionName = "0.5.0"
        if (!providers.gradleProperty("saganak.release").isPresent) ndk { abiFilters += "arm64-v8a" }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("debug")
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

    sourceSets["main"].jniLibs.directories.add(rootProject.layout.buildDirectory.dir("rust/jniLibs").get().asFile.path)

    packaging {
        // ffmpeg runs as a separate process, so it has to be unpacked from the APK.
        jniLibs.useLegacyPackaging = true
    }

    androidResources {
        generateLocaleConfig = true
        localeFilters += listOf("en", "tr")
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
}

tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }.configureEach {
    dependsOn(":buildRustAndroid")
}
