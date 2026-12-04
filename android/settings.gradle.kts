// The Gradle settings of the Game Bridge phone app: the project name and where plugins and libraries come from.
// Gradle reads it before every build (android/gradlew). It uses Google's, Maven Central's and the Gradle plugin repositories.
// Main parts: pluginManagement (plugin sources), dependencyResolutionManagement (library sources), and the :app module.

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
rootProject.name = "GameBridge"
include(":app")
