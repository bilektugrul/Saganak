import org.jetbrains.compose.desktop.application.dsl.TargetFormat
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.compose.multiplatform)
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
}

val skikoTarget = run {
    val os = System.getProperty("os.name").lowercase()
    val arch = if (System.getProperty("os.arch") in setOf("aarch64", "arm64")) "arm64" else "x64"
    when {
        os.startsWith("windows") -> "windows"
        os.startsWith("mac") -> "macos"
        else -> "linux"
    } + "-$arch"
}

dependencies {
    implementation("org.jetbrains.skiko:skiko-awt-runtime-$skikoTarget:${libs.versions.skiko.get()}")
    implementation(project(":shared"))
    implementation(libs.androidx.sqlite.bundled)
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons)
    implementation(libs.kotlinx.coroutines.swing)
    implementation(libs.kotlinx.serialization.json)
    testImplementation(libs.junit)
}

compose.desktop {
    application {
        mainClass = "dev.saganak.desktop.MainKt"
        jvmArgs += "--enable-native-access=ALL-UNNAMED"
        nativeDistributions {
            targetFormats(TargetFormat.Msi, TargetFormat.Dmg, TargetFormat.Deb)
            packageName = "Saganak"
            packageVersion = "0.2.0"
            description = "Saganak indirme yöneticisi"
            vendor = "Saganak"
            modules("java.instrument", "jdk.unsupported", "jdk.localedata")
            windows {
                iconFile.set(project.file("icons/saganak.ico"))
                menuGroup = "Saganak"
                perUserInstall = true
                shortcut = true
                upgradeUuid = "118c6827-548b-415d-b37f-7cf07d4f5857"
            }
            macOS {
                iconFile.set(project.file("icons/saganak.icns"))
                bundleID = "dev.saganak.desktop"
            }
            linux {
                iconFile.set(project.file("icons/saganak.png"))
            }
        }
    }
}

tasks.test {
    systemProperty("saganak.renderDir", layout.buildDirectory.dir("render").get().asFile.path)
}
