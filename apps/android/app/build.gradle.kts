import com.android.build.api.artifact.SingleArtifact
import javax.xml.parsers.DocumentBuilderFactory
import javax.xml.transform.OutputKeys
import javax.xml.transform.TransformerFactory
import javax.xml.transform.dom.DOMSource
import javax.xml.transform.stream.StreamResult
import org.w3c.dom.Element

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

/** [value] with only letters, digits and `:/._-` kept (null reads as empty). */
fun plain(value: String?): String = (value ?: "").filter { it.isLetterOrDigit() || it in ":/._-" }

/** A Java string literal of the web address [value] (null reads as empty); only characters of an address are kept. */
fun link(value: String?): String = "\"" + (value ?: "").filter { it.isLetterOrDigit() || it in ":/._-?=&%~+#" } + "\""

/** A Java string literal of [value] (null reads as empty); only letters, digits and `:/._-` are kept. */
fun quoted(value: String?): String = "\"" + plain(value) + "\""

/**
 * Moves every component that a library declares (Firebase's receiver and services, its init provider, Google Play
 * services' activity, AndroidX's start-up provider…) into the ":sync" process (ADR-0036 points 1, 2 and 5): only the
 * app's own components outside `.sync` run in the keyboard's process, whatever a library adds in a later version.
 * A library component that asks for another process fails the build. `check-sync-split.sh` checks the result in the
 * built APK.
 */
abstract class SyncProcessManifest : DefaultTask() {
    @get:InputFile
    abstract val mergedManifest: RegularFileProperty

    @get:OutputFile
    abstract val updatedManifest: RegularFileProperty

    @TaskAction
    fun move() {
        val ns = "http://schemas.android.com/apk/res/android"
        val factory = DocumentBuilderFactory.newInstance().apply { isNamespaceAware = true }
        val doc = factory.newDocumentBuilder().parse(mergedManifest.get().asFile)
        val app = doc.documentElement.getElementsByTagName("application").item(0) as Element
        val children = app.childNodes
        for (i in 0 until children.length) {
            val c = children.item(i) as? Element ?: continue
            if (c.tagName !in setOf("activity", "service", "receiver", "provider")) continue
            val name = c.getAttributeNS(ns, "name")
            if (name.startsWith("com.gotolisto.iamb.")) continue
            val process = c.getAttributeNS(ns, "process")
            if (process.isNotEmpty() && process != ":sync") {
                throw GradleException("$name asks for the process $process; library components run in :sync")
            }
            c.setAttributeNS(ns, "android:process", ":sync")
        }
        TransformerFactory.newInstance().newTransformer().apply {
            setOutputProperty(OutputKeys.ENCODING, "utf-8")
        }.transform(DOMSource(doc), StreamResult(updatedManifest.get().asFile))
    }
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

        // The sync project (ADR-0036): the same repository variables as the desktop build. Empty in a build
        // without them; the Account screen then says sync is not set up. A publishable key, not a secret.
        buildConfigField("String", "IAMB_PROJECT_URL", quoted(System.getenv("IAMB_PROJECT_URL")))
        buildConfigField("String", "IAMB_PROJECT_KEY", quoted(System.getenv("IAMB_PROJECT_KEY")))

        // Where "Join the Cashmere waitlist" leads (a sign-up form), as a repository variable. Empty: the app only
        // remembers that the person asked.
        buildConfigField("String", "IAMB_WAITLIST_URL", link(System.getenv("IAMB_WAITLIST_URL")))

        // Push (ADR-0036 point 5): the Firebase app's values, as repository variables (no google-services.json and
        // no Google plugin). Firebase's init provider, in ":sync", reads these resources; without an app id it sets
        // nothing up and the phone syncs every 15 minutes. Identifiers of the app, not secrets.
        resValue("string", "google_app_id", plain(System.getenv("IAMB_FIREBASE_APP_ID")))
        resValue("string", "project_id", plain(System.getenv("IAMB_FIREBASE_PROJECT_ID")))
        resValue("string", "google_api_key", plain(System.getenv("IAMB_FIREBASE_API_KEY")))
        resValue("string", "gcm_defaultSenderId", plain(System.getenv("IAMB_FIREBASE_SENDER_ID")))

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

    buildFeatures {
        buildConfig = true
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

androidComponents {
    onVariants { variant ->
        val task = project.tasks.register<SyncProcessManifest>("${variant.name}SyncProcessManifest")
        variant.artifacts.use(task)
            .wiredWithFiles(SyncProcessManifest::mergedManifest, SyncProcessManifest::updatedManifest)
            .toTransform(SingleArtifact.MERGED_MANIFEST)
    }
}

dependencies {
    // UniFFI's generated Kotlin talks to the Rust library through JNA. The @aar carries JNA's Android library.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    // Push (ADR-0036 point 5): Firebase Cloud Messaging, used only by the ":sync" process (see SyncProcessManifest).
    implementation("com.google.firebase:firebase-messaging:24.1.0")
    // The plans (Merino, a subscription): Google Play Billing, used only by the ":sync" process (sync/PlayBilling.kt).
    implementation("com.android.billingclient:billing:7.1.1")
}
