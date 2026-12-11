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
rootProject.name = "DroidDeck"
include(":app")

// The shared About page lives in its own project, next to this one (../AboutKit). Every build
// uses its current version, so a change there reaches this app with its next release. This app's
// own part of the page (changelog, licences) is ../about-page.json.
include(":about")
project(":about").projectDir = file("../../AboutKit/about")
