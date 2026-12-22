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
        // RuStore's Pay SDK (the relay license's purchase), and only what comes from there.
        maven("https://nexus-external.rustore.ru/repository/maven-rustore-exposed") {
            content {
                includeGroupByRegex("ru\\.rustore\\..*")
                includeGroupByRegex("ru\\.vk\\..*")
                includeGroupByRegex("ru\\.ok\\..*")
            }
        }
    }
}
rootProject.name = "Mau"
include(":app")
