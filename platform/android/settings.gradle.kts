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
        // Light publishes the Tool Manager client here alone.
        exclusiveContent {
            forRepository { maven("https://jitpack.io") }
            filter { includeGroup("com.github.lightphone.light-tool-manager") }
        }
    }
}

rootProject.name = "InkCounter"

include(":app")

providers.gradleProperty("inkAppAndroid").orNull?.let { path ->
    if (file("$path/build.gradle.kts").isFile) {
        include(":app-native")
        project(":app-native").projectDir = file(path)
    }
}
