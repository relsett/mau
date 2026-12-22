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
        // versionName follows the iPhone app's MARKETING_VERSION (ios/project.yml); versionCode
        // goes up by one for every APK published with a host release that changed the app.
        versionCode = 7
        versionName = "1.1"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        // Only the ABIs mau-core was built for (JNA brings its own for many more), so a phone
        // the app cannot run on refuses to install it.
        file("src/main/jniLibs").listFiles { f -> f.isDirectory }?.let { abis -> ndk.abiFilters += abis.map { it.name } }
        // Firebase for push, from google-services.json outside the repository (`firebaseConfig`);
        // without it the app builds and runs, with no push.
        for ((name, value) in firebaseConfig(applicationId!!)) buildConfigField("String", name, "\"$value\"")
    }

    // The release key, the same for every APK, or Android refuses the update (only an uninstall,
    // which takes the pairing with it, would let it in): MAU_ANDROID_KEYSTORE (a PKCS12 file,
    // key `mau`) and MAU_ANDROID_KEYSTORE_PASSWORD, from ~/.config/mau/release.env. Without
    // them assembleRelease builds an unsigned APK (app-release-unsigned.apk);
    // scripts/release-host publishes only a signed one.
    val keystore = System.getenv("MAU_ANDROID_KEYSTORE")?.takeIf { it.isNotEmpty() }
    val keystorePassword = System.getenv("MAU_ANDROID_KEYSTORE_PASSWORD")?.takeIf { it.isNotEmpty() }
    if (keystore != null) {
        require(file(keystore).isFile) { "MAU_ANDROID_KEYSTORE: no keystore at $keystore" }
        requireNotNull(keystorePassword) { "MAU_ANDROID_KEYSTORE is set, MAU_ANDROID_KEYSTORE_PASSWORD is not" }
        signingConfigs.create("release") {
            storeFile = file(keystore)
            storePassword = keystorePassword
            keyAlias = "mau"
            keyPassword = keystorePassword
            storeType = "pkcs12"
            // v3 as well as v2, so the key can be rotated one day without an uninstall.
            enableV3Signing = true
        }
    }

    buildTypes {
        release {
            // Off for now: JNA and UniFFI's bindings reach their classes by reflection, and a
            // shrunk build has not been through the tour on a phone.
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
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

    // CameraX's appcompat brings Fragment 1.1, whose FragmentActivity mishandles permission
    // results; the app has only a ComponentActivity, so release builds' lint need not stop on it.
    lint.disable += "InvalidFragmentVersionForActivityResult"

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
    // The relay license's purchase: RuStore's Pay SDK, started only when it is needed (RuStore).
    implementation(libs.rustore.pay)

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
