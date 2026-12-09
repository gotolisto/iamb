package com.gotolisto.iamb.sync

import android.app.Application
import android.content.Context
import android.os.Build
import android.util.Log
import com.gotolisto.iamb.BuildConfig
import java.io.File
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import uniffi.iamb_sync_ffi.RoundOutcome
import uniffi.iamb_sync_ffi.SyncAgent
import uniffi.iamb_sync_ffi.SyncConfig
import uniffi.iamb_sync_ffi.SyncException

/**
 * The sync agent of the ":sync" process (ADR-0036): the only code that loads `libiamb_sync_ffi.so`. Every use
 * checks first that it runs in ":sync", so a mistake that reached it from the keyboard's process fails at once
 * instead of putting network code next to what the user types.
 */
object SyncProcess {

    private const val TAG = "IambSync"

    /** The one thread that runs the agent's calls (each may wait for the network). */
    val io: ExecutorService = Executors.newSingleThreadExecutor { r -> Thread(r, "iamb-sync") }

    private var agent: SyncAgent? = null

    /** The name of the process this code runs in. */
    private fun processName(): String =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            Application.getProcessName()
        } else {
            runCatching { File("/proc/self/cmdline").readText().trimEnd('\u0000') }.getOrDefault("")
        }

    @Synchronized
    fun agent(context: Context): SyncAgent {
        check(processName().endsWith(":sync")) { "the sync library may only be loaded in the :sync process" }
        agent?.let { return it }
        val app = context.applicationContext
        val version = runCatching { app.packageManager.getPackageInfo(app.packageName, 0).versionName }.getOrNull()
        val created = SyncAgent(
            SyncConfig(
                libraryDir = File(app.noBackupFilesDir, "library").path,
                stateDir = File(app.noBackupFilesDir, "sync").path,
                projectUrl = BuildConfig.IAMB_PROJECT_URL,
                projectKey = BuildConfig.IAMB_PROJECT_KEY,
                deviceName = Build.MODEL ?: "Android phone",
                appVersion = version ?: "0",
            ),
            KeystoreVault(app),
        )
        agent = created
        // The rounds every 15 minutes run exactly while signed in (a reinstall or a cleared job list loses them).
        val signedIn = created.status().signedIn
        SyncRequests.periodic(app, signedIn)
        // The push token, if this one has not been sent lately (ADR-0036 point 5).
        if (signedIn) Push.register(app)
        return created
    }

    /**
     * One round, on the calling thread. Tells the main process when the library changed, and stops the rounds
     * when the account is gone. Answers whether a round should be tried again later (no network, busy).
     */
    fun round(context: Context): Boolean {
        val app = context.applicationContext
        return try {
            val outcome: RoundOutcome = agent(app).syncNow()
            if (outcome.libraryChanged) SyncRequests.libraryChanged(app)
            false
        } catch (e: SyncException.SignedOut) {
            SyncRequests.periodic(app, false)
            false
        } catch (e: SyncException.SessionEnded) {
            // The library set aside what came from others' folders (D14).
            SyncRequests.periodic(app, false)
            Push.forget(app)
            SyncRequests.libraryChanged(app)
            false
        } catch (e: SyncException.NotConfigured) {
            false
        } catch (e: SyncException.Network) {
            true
        } catch (e: SyncException.RateLimited) {
            true
        } catch (e: SyncException.Library) {
            Log.w(TAG, "the round could not use the library: ${e.message}")
            true
        } catch (e: SyncException) {
            Log.w(TAG, "the round did not finish: ${e.javaClass.simpleName}")
            false
        }
    }
}
