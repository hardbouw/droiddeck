import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
    id("com.google.protobuf")
}

// Signing follows Toolify: values come from the git-ignored android/local.properties
// (or environment variables). The keystore itself never lives in this repo.
val localProps = Properties().apply {
    val f = rootProject.file("local.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}
fun propOrEnv(name: String): String? = localProps.getProperty(name) ?: System.getenv(name)

// Version code = number of commits, so every build sent as an update is newer.
val gitCommitCount: Int = runCatching {
    providers.exec { commandLine("git", "rev-list", "--count", "HEAD") }.standardOutput.asText.get().trim().toInt()
}.getOrDefault(1)

android {
    namespace = "za.co.hbit.droiddeck"
    compileSdk = 35

    defaultConfig {
        applicationId = "za.co.hbit.droiddeck"
        minSdk = 30
        targetSdk = 35
        versionCode = propOrEnv("DROIDDECK_VERSION_CODE")?.toInt() ?: gitCommitCount
        versionName = propOrEnv("DROIDDECK_VERSION_NAME") ?: "0.1.0"
    }

    signingConfigs {
        create("release") {
            val storeFilePath = propOrEnv("TOOLIFY_ANDROID_KEYSTORE_FILE")
            val storePassword = propOrEnv("TOOLIFY_ANDROID_KEYSTORE_PASSWORD")
            val keyAlias = propOrEnv("TOOLIFY_ANDROID_KEY_ALIAS")
            val keyPassword = propOrEnv("TOOLIFY_ANDROID_KEY_PASSWORD")
            if (!storeFilePath.isNullOrBlank() && !storePassword.isNullOrBlank() &&
                !keyAlias.isNullOrBlank() && !keyPassword.isNullOrBlank()
            ) {
                storeFile = file(storeFilePath)
                this.storePassword = storePassword
                this.keyAlias = keyAlias
                this.keyPassword = keyPassword
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            val releaseSigning = signingConfigs.getByName("release")
            if (releaseSigning.storeFile != null) {
                signingConfig = releaseSigning
            } else if (gradle.startParameter.taskNames.any { it.contains("Release", ignoreCase = true) }) {
                throw GradleException(
                    "Release signing not configured. Set TOOLIFY_ANDROID_KEYSTORE_FILE/PASSWORD/KEY_ALIAS/KEY_PASSWORD " +
                        "in android/local.properties (see docs/BUILD.md)."
                )
            }
        }
        debug {
            // Same applicationId as release: the desktop looks for za.co.hbit.droiddeck.
            versionNameSuffix = "-debug"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true }

    // Shared protocol definition (also used by the Rust core).
    ((sourceSets["main"] as ExtensionAware).extensions.getByName("proto") as SourceDirectorySet).srcDir("../../proto")
}

protobuf {
    protoc { artifact = "com.google.protobuf:protoc:3.25.5" }
    generateProtoTasks {
        all().forEach { task ->
            task.builtins { create("java") { option("lite") } }
        }
    }
}

dependencies {
    implementation("com.google.protobuf:protobuf-javalite:3.25.5")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.camera:camera-camera2:1.4.1")
    implementation("androidx.camera:camera-lifecycle:1.4.1")
    implementation("androidx.camera:camera-view:1.4.1")
    implementation("com.google.mlkit:barcode-scanning:17.3.0")
}
