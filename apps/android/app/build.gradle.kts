plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.gotolisto.iamb"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.gotolisto.iamb"
        minSdk = 26
        targetSdk = 35
        // Each CI build gets a higher number, so a newer APK installs over an older one.
        val build = System.getenv("GITHUB_RUN_NUMBER")?.toIntOrNull() ?: 1
        versionCode = build
        versionName = "0.1.$build-test"

        // The Rust engine is built for these (64-bit phones, 32-bit phones, the emulator on a PC). See build-rust.sh.
        ndk {
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
    }

    signingConfigs {
        // A fixed debug key, committed on purpose: every test build is signed the same way, so it installs
        // over the previous one without uninstalling. It signs test builds only; a Play release uses a
        // secret key that is never in the repository.
        getByName("debug") {
            storeFile = file("debug.keystore")
            storePassword = "android"
            keyAlias = "androiddebugkey"
            keyPassword = "android"
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    // UniFFI's generated Kotlin talks to the Rust library through JNA. The @aar carries JNA's Android library.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}
