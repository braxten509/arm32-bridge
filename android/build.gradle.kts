// The top-level Gradle build file of the Game Bridge phone app.
// Gradle reads it first when building (android/gradlew); the real app settings are in app/build.gradle.kts.
// It only names the Android and Kotlin Compose plugin versions that the app module then turns on.

plugins {
    id("com.android.application") version "9.4.1" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.20" apply false
}
