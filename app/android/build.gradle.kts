allprojects {
    repositories {
        google()
        mavenCentral()
    }
}

val newBuildDir: Directory =
    rootProject.layout.buildDirectory
        .dir("../../build")
        .get()
rootProject.layout.buildDirectory.value(newBuildDir)

subprojects {
    val newSubprojectBuildDir: Directory = newBuildDir.dir(project.name)
    project.layout.buildDirectory.value(newSubprojectBuildDir)
}
subprojects {
    project.evaluationDependsOn(":app")
}

// Some Flutter plugins (receive_sharing_intent's own android/build.gradle,
// for one) don't pin their own Kotlin JVM target/Java compatibility,
// letting it drift to whatever JDK actually runs Gradle — which, on a
// machine with a newer JDK installed than what :app targets, diverges from
// :app's Java 17 and Gradle refuses to build the module at all
// ("Inconsistent JVM Target Compatibility Between Java and Kotlin Tasks").
// Force every subproject with a Kotlin Android extension to the same
// target :app already uses (see app/build.gradle.kts's matching block).
subprojects {
    // AGP reads `android.compileOptions`, not the generic `JavaCompile`
    // task's `sourceCompatibility`/`targetCompatibility` properties, as the
    // authoritative source for an Android module's javac target — poking
    // the task directly (tried first) gets silently overwritten back to
    // AGP's own default (11) during its own configuration.
    plugins.withId("com.android.library") {
        extensions.configure<com.android.build.gradle.LibraryExtension> {
            compileOptions {
                sourceCompatibility = JavaVersion.VERSION_17
                targetCompatibility = JavaVersion.VERSION_17
            }
        }
    }
    plugins.withId("org.jetbrains.kotlin.android") {
        extensions.configure<org.jetbrains.kotlin.gradle.dsl.KotlinAndroidProjectExtension> {
            compilerOptions {
                jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
            }
        }
    }
}

tasks.register<Delete>("clean") {
    delete(rootProject.layout.buildDirectory)
}
