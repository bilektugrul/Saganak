import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    alias(libs.plugins.kotlin.multiplatform)
    alias(libs.plugins.android.kotlin.multiplatform.library)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.compose.multiplatform)
}

kotlin {
    android {
        namespace = "dev.saganak.shared"
        compileSdk = 37
        minSdk = 26
        compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
        androidResources { enable = true }
    }

    sourceSets {
        commonMain.dependencies {
            api(project(":engine"))
            api(libs.compose.runtime)
            api(libs.compose.ui)
            api(libs.compose.foundation)
            api(libs.compose.material3)
            api(libs.compose.resources)
            api(libs.compose.material.icons)
            api(libs.androidx.sqlite)
            api(libs.jb.lifecycle.runtime.compose)
            api(libs.jb.lifecycle.viewmodel.compose)
            implementation(libs.kotlinx.serialization.json)
            implementation("${libs.jna.get()}@aar")
        }
        commonMain.get().kotlin.srcDir(rootProject.layout.buildDirectory.dir("rust/kotlin"))
    }
}

compose.resources {
    publicResClass = true
    packageOfResClass = "dev.saganak.resources"
    generateResClass = always
}

tasks.matching { it.name.startsWith("compile") }.configureEach {
    dependsOn(":generateRustBindings")
}
