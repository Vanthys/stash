import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

// Builds libstash_bridge.so into jniLibs.
// Priority for ABIs to build:
// 1. Explicit property: -Pstash.abis=arm64-v8a
// 2. Flutter's target platform passed during `flutter run` / `flutter build`: -Ptarget-platform=android-arm64
// 3. Modern default ABIs (arm64-v8a, armeabi-v7a, x86_64), omitting obsolete 32-bit x86.
fun targetPlatformToAbi(platform: String): String = when (platform.trim()) {
    "android-arm64" -> "arm64-v8a"
    "android-arm" -> "armeabi-v7a"
    "android-x64" -> "x86_64"
    "android-x86" -> "x86"
    else -> platform.trim()
}

val stashAbis: List<String> = run {
    val explicit = findProperty("stash.abis") as String?
    if (!explicit.isNullOrBlank()) {
        return@run explicit.split(",").map { it.trim() }.filter { it.isNotEmpty() }
    }
    val targetPlatform = findProperty("target-platform") as String?
    if (!targetPlatform.isNullOrBlank()) {
        return@run targetPlatform.split(",").map { targetPlatformToAbi(it) }.filter { it.isNotEmpty() }.distinct()
    }
    listOf("arm64-v8a", "armeabi-v7a", "x86_64")
}

val isRelease = (findProperty("stash.release") as String?)?.toBooleanStrictOrNull() ?: true

val cargoNdkBuildStashBridge = tasks.register<Exec>("cargoNdkBuildStashBridge") {
    val workspaceDir = rootProject.projectDir.resolve("../..")
    workingDir = workspaceDir

    // Track inputs and outputs so Gradle can skip this task when Rust code is unchanged.
    inputs.property("abis", stashAbis.sorted())
    inputs.property("isRelease", isRelease)
    inputs.file(workspaceDir.resolve("Cargo.toml"))
    inputs.file(workspaceDir.resolve("Cargo.lock"))
    inputs.file(workspaceDir.resolve("bridge/Cargo.toml"))
    inputs.files(
        project.fileTree(workspaceDir.resolve("bridge/src")) {
            exclude("**/.*")
        },
        project.fileTree(workspaceDir.resolve("core")) {
            exclude("**/.*", "**/target/**")
        },
    )
    outputs.files(
        stashAbis.map { abi ->
            workspaceDir.resolve("app/android/app/src/main/jniLibs/$abi/libstash_bridge.so")
        },
    )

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
            ) +
            (if (isRelease) listOf("--release") else emptyList()) +
            listOf(
                "-p",
                "stash-bridge",
            ),
    )
}

tasks.matching { it.name == "preBuild" }.configureEach {
    dependsOn(cargoNdkBuildStashBridge)
}

// Release signing key, from android/key.properties (gitignored): storeFile,
// storePassword, keyAlias, keyPassword. Android only installs an update signed
// with the same key, so this key must never change once builds ship.
val releaseKey: Map<String, String>? = rootProject.file("key.properties")
    .takeIf { it.exists() }
    ?.let { f ->
        Properties().apply { f.inputStream().use { load(it) } }
            .let { p -> p.stringPropertyNames().associateWith { p.getProperty(it) } }
    }

android {
    namespace = "com.vanthys.stash"
    // receive_sharing_intent 1.9 needs 37; Flutter defaults to 36.
    compileSdk = 37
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
        // Package only the ABIs built above: jniLibs keeps the Rust bridge
        // from earlier builds for other ABIs, and plugins build for all.
        ndk {
            abiFilters.addAll(stashAbis)
        }
    }

    signingConfigs {
        if (releaseKey != null) {
            create("release") {
                storeFile = file(releaseKey.getValue("storeFile"))
                storePassword = releaseKey.getValue("storePassword")
                keyAlias = releaseKey.getValue("keyAlias")
                keyPassword = releaseKey.getValue("keyPassword")
            }
        }
    }

    buildTypes {
        release {
            signingConfig = if (releaseKey != null) {
                signingConfigs.getByName("release")
            } else {
                logger.warn("android/key.properties not found: signing the release build with the debug key")
                signingConfigs.getByName("debug")
            }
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
