import groovy.json.JsonSlurper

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
        // Firebase for push, from google-services.json outside the repository (`firebaseConfig`);
        // without it the app builds and runs, with no push.
        for ((name, value) in firebaseConfig(applicationId!!)) buildConfigField("String", name, "\"$value\"")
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
    // Push: FCM. Without google-services.json it is never started (Push.start).
    implementation(libs.firebase.messaging)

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

/**
 * What Firebase needs of the project's google-services.json, read the way the relay's token is
 * (core/build.rs): from `MAU_GOOGLE_SERVICES`, or ~/.config/mau/google-services.json. Missing or
 * not for this app, every value is empty and the app has no push.
 */
fun firebaseConfig(app: String): Map<String, String> {
    val path = System.getenv("MAU_GOOGLE_SERVICES")?.takeIf { it.isNotEmpty() }
        ?: "${System.getProperty("user.home")}/.config/mau/google-services.json"
    val values = mutableMapOf("FCM_APP_ID" to "", "FCM_API_KEY" to "", "FCM_PROJECT_ID" to "", "FCM_SENDER_ID" to "")
    val file = file(path)
    if (!file.isFile) return values
    @Suppress("UNCHECKED_CAST")
    runCatching {
        val json = JsonSlurper().parse(file) as Map<String, Any?>
        val project = json["project_info"] as Map<String, Any?>
        val client = (json["client"] as List<Map<String, Any?>>).first {
            ((it["client_info"] as Map<String, Any?>)["android_client_info"] as Map<String, Any?>)["package_name"] == app
        }
        values["FCM_APP_ID"] = (client["client_info"] as Map<String, Any?>)["mobilesdk_app_id"].toString()
        values["FCM_API_KEY"] = ((client["api_key"] as List<Map<String, Any?>>).first())["current_key"].toString()
        values["FCM_PROJECT_ID"] = project["project_id"].toString()
        values["FCM_SENDER_ID"] = project["project_number"].toString()
    }.onFailure { logger.warn("$path: not a google-services.json for $app, no push (${it.message})") }
    // Only what a JSON value of these can hold, so nothing breaks out of the Java string.
    if (values.values.any { v -> !v.all { it.isLetterOrDigit() || it in ":-_." } }) values.replaceAll { _, _ -> "" }
    return values
}

val copyNotices = tasks.register<Copy>("copyNotices") {
    from(rootProject.file("../THIRD_PARTY_NOTICES"))
    into(layout.buildDirectory.dir("generated/notices"))
}
tasks.named("preBuild") { dependsOn(copyNotices) }
