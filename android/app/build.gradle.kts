plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

android {
    // The same identifier as the iPhone app's bundle ID; like it, it is for good.
    namespace = "com.relsett.mau"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.relsett.mau"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    // mau-core and its Kotlin bindings come from scripts/build-android-core; neither is in git.
    sourceSets["main"].java.srcDir("src/main/generated")
    // The licenses screen shows the repository's THIRD_PARTY_NOTICES (the core's Rust crates),
    // copied in at build time (`copyNotices`).
    sourceSets["main"].assets.srcDir(layout.buildDirectory.dir("generated/notices"))
    // whisper.cpp for dictation comes from scripts/build-android-whisper; not in git either.
    sourceSets["main"].jniLibs.srcDir("src/main/whisperLibs")

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // Unit tests run on the JVM: android.util.Log and the like answer with defaults there.
    testOptions.unitTests.isReturnDefaultValues = true

    buildFeatures {
        compose = true
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.compose.ui)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.compose.material.icons.core)
    implementation(libs.navigation.compose)
    implementation(libs.camera.camera2)
    implementation(libs.camera.lifecycle)
    implementation(libs.camera.view)
    // QR codes without Google Play services.
    implementation(libs.zxing.core)
    implementation(libs.coroutines.android)
    implementation("${libs.jna.get()}@aar")

    testImplementation(libs.junit)
    testImplementation(libs.coroutines.test)
    // The real org.json: the Android jar's is only stubs on the JVM.
    testImplementation(libs.json)

    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.rules)
    debugImplementation(libs.compose.ui.test.manifest)
}

val copyNotices = tasks.register<Copy>("copyNotices") {
    from(rootProject.file("../THIRD_PARTY_NOTICES"))
    into(layout.buildDirectory.dir("generated/notices"))
}
tasks.named("preBuild") { dependsOn(copyNotices) }
