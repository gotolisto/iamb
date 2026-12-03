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
        versionCode = 1
        versionName = "0.0.1-quicktest"

        // The Rust engine is built for these two (phones, and the emulator on a PC). See build-rust.sh.
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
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
