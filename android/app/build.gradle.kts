plugins {
    id("com.android.application")
}

// The app's version comes from the workspace (passed in by
// scripts/build-android.sh); 0.1.0 becomes version code 100.
val hcVersion = (project.findProperty("hcVersion") as String?) ?: "0.1.0"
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
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            // Test-signed for now (like the unsigned Windows installer):
            // installs by hand, not through a store.
            signingConfig = signingConfigs.getByName("debug")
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
