// Versions live here, in one place. Bump them together: the Android Gradle plugin needs a minimum Gradle
// (gradle/wrapper/gradle-wrapper.properties) and JDK (17), and the CI workflow installs that JDK.
plugins {
    id("com.android.application") version "8.13.0" apply false
    id("org.jetbrains.kotlin.android") version "2.2.20" apply false
}
