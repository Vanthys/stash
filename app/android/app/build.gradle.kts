plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

// === Rust bridge (stash-bridge) ===
// Same story as windows/CMakeLists.txt's "Rust bridge" section: codegen only
// generates the Dart<->Rust FFI glue, it doesn't build or bundle the native
// library. On Android that means a `libstash_bridge.so` per ABI under
// src/main/jniLibs/ — this task builds all four via `cargo ndk` (which wraps
// the NDK's per-ABI linker/sysroot setup) and copies them there directly.
// Always built in `--release` mode regardless of the Flutter build type: a
// debug cargo build is enormous and slow to load on-device, and there's
// nothing Android-debugger-relevant inside the Rust side to step through.
// ABIs to build, comma-separated. Defaults to all four; for a quick build on
// a modern phone: `-Pstash.abis=arm64-v8a` (or set it in ~/.gradle/gradle.properties).
val stashAbis = (findProperty("stash.abis") as String? ?: "arm64-v8a,armeabi-v7a,x86_64,x86")
    .split(",").map { it.trim() }.filter { it.isNotEmpty() }

val cargoNdkBuildStashBridge = tasks.register<Exec>("cargoNdkBuildStashBridge") {
    val workspaceDir = rootProject.projectDir.resolve("../..")
    workingDir = workspaceDir
    commandLine(
        listOf("cargo", "ndk") +
            stashAbis.flatMap { listOf("-t", it) } +
            listOf(
                "-o",
                "app/android/app/src/main/jniLibs",
                "-P",
                "24", // matches flutter.minSdkVersion
                "--",
                "build",
                "--release",
                "-p",
                "stash-bridge",
            ),
    )
}

tasks.matching { it.name == "preBuild" }.configureEach {
    dependsOn(cargoNdkBuildStashBridge)
}

android {
    namespace = "com.vanthys.stash"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "com.vanthys.stash"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    buildTypes {
        release {
            // TODO: Add your own signing config for the release build.
            // Signing with the debug keys for now, so `flutter run --release` works.
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
