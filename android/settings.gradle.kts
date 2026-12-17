// Hypercube for Android: the Gradle project that wraps the Rust app
// (crates/hc-android, built as libhypercube.so) into an APK.
// Build it with scripts/build-android.sh.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "Hypercube"
include(":app")
