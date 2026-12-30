plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "dev.ebe.example.feedreader"
    compileSdk = 37
    defaultConfig {
        applicationId = "dev.ebe.example.feedreader"
        minSdk = 28
        targetSdk = 37
        versionCode = 1
        versionName = "1.0"
        ndk { abiFilters += "arm64-v8a" }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
    sourceSets["main"].apply {
        // the bindings that `ebe run --bin bindgen` writes
        kotlin.directories.add("../generated")
        // the library that `ebe bundle --target android` writes
        jniLibs.directories.add("../../../.ebe/bundle/android/release/jniLibs")
    }
}

kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.08.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
}
