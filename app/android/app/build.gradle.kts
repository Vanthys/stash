plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

// Builds libstash_bridge.so into jniLibs. Always release: debug builds are huge and slow on-device.
// Faster local build: -Pstash.abis=arm64-v8a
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
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    buildTypes {
        release {
            // TODO: real release signing.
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
