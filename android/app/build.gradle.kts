plugins {
    id("com.android.application")
}

// The app's version comes from the workspace (passed in by
// scripts/build-android.sh); 0.1.0 becomes version code 100.
val hcVersion = (project.findProperty("hcVersion") as String?) ?: "0.4.1"
// arm64-v8a for devices; x86_64 only for CI's emulator check
val hcAbi = (project.findProperty("hcAbi") as String?) ?: "arm64-v8a"
val hcCode = hcVersion.split(".").map { it.takeWhile(Char::isDigit).toIntOrNull() ?: 0 }
    .let { (it.getOrElse(0) { 0 } * 10000) + (it.getOrElse(1) { 0 } * 100) + it.getOrElse(2) { 0 } }

android {
    namespace = "app.hypercube"
    compileSdk = 35

    defaultConfig {
        applicationId = "app.hypercube"
        minSdk = 29
        targetSdk = 35
        versionCode = hcCode
        versionName = hcVersion
        ndk {
            abiFilters += hcAbi
        }
        // The emulator check presses buttons through an intent; an app that
        // people install must not listen to it, as any other app could send it.
        buildConfigField("boolean", "TEST_BUTTONS", (hcAbi != "arm64-v8a").toString())
    }

    // Android accepts an update only when it is signed with the same key as
    // the app it replaces, so releases need one key that never changes: a
    // PKCS#12 file named by HC_ANDROID_KEYSTORE (CI takes it from the
    // repository's secrets; see "Android signing key" in the README).
    val keystore = System.getenv("HC_ANDROID_KEYSTORE")?.takeIf { it.isNotEmpty() }
    if (keystore != null) {
        signingConfigs.create("hypercube") {
            storeFile = file(keystore)
            storeType = "pkcs12"
            storePassword = System.getenv("HC_ANDROID_KEYSTORE_PASSWORD")
            keyAlias = "hypercube"
            keyPassword = System.getenv("HC_ANDROID_KEYSTORE_PASSWORD")
        }
    }

    buildFeatures {
        buildConfig = true
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Without that key (pull requests, local builds) the APK is
            // test-signed: it installs by hand but cannot replace a release.
            signingConfig = signingConfigs.getByName(if (keystore != null) "hypercube" else "debug")
        }
    }

    // PDFium and ONNX Runtime are opened by path from the app's library
    // folder, so the libraries must be unpacked there.
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }

    androidResources {
        noCompress += "onnx"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("androidx.core:core:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime:2.8.7")
    implementation("androidx.camera:camera-camera2:1.4.1")
    implementation("androidx.camera:camera-lifecycle:1.4.1")
}
