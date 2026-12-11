plugins {
    id("com.android.application") version "9.5.1" apply false
    // The shared About page (../../AboutKit/about, see settings.gradle.kts) is a library module.
    id("com.android.library") version "9.5.1" apply false
    // AGP 9 compiles Kotlin itself; declaring KGP here pins the Kotlin version it uses.
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
    id("org.jetbrains.kotlin.plugin.compose") version "2.4.21" apply false
    id("com.google.protobuf") version "0.10.1" apply false
}
