package com.gotolisto.iamb

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import java.io.File
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import uniffi.iamb_ffi.ImeEngine
import uniffi.iamb_ffi.LibraryFolder
import uniffi.iamb_ffi.LibrarySnippet
import uniffi.iamb_ffi.SnippetLibrary
import com.gotolisto.iamb.sync.SyncRequests

/**
 * The phone's library (`library.db`, ADR-0036 point 3) for everything in this process: the app's screen, the
 * Accessibility service, the keyboard and the text menu.
 *
 * The database is opened for one call at a time and closed again, always on [io], never on the main thread.
 * After a change ([changed]) the snippet list is read again and every listener hears it on the main thread;
 * the engines then read the library again ([reload]). A change the sync process made arrives as a broadcast
 * ([SyncRequests.onLibraryChanged]); a change made here asks it for a round ([SyncRequests.soon]). Nothing here
 * uses the network.
 *
 * The engines expand only the snippets the plan keeps on ([Plan.onLimit]); a change of plan arrives like a
 * change of the library.
 */
object Library {

    private const val TAG = "IambLibrary"

    /** The one thread that touches the database. */
    val io: ExecutorService = Executors.newSingleThreadExecutor { r -> Thread(r, "iamb-library") }

    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArraySet<() -> Unit>()
    private var library: SnippetLibrary? = null

    /** The snippets as last read, by abbreviation; null until the first read finishes. */
    @Volatile
    var snippets: List<LibrarySnippet>? = null
        private set

    /** The personal folders as last read, as a tree (each folder before its sub-folders); empty until then. */
    @Volatile
    var folders: List<LibraryFolder> = emptyList()
        private set

    /** Why the library could not be read the last time, or null. */
    @Volatile
    var problem: String? = null
        private set

    /** The library in the app's no-backup files (it syncs instead, and holds nothing a backup should copy). */
    @Synchronized
    fun get(context: Context): SnippetLibrary =
        library ?: SnippetLibrary(File(context.applicationContext.noBackupFilesDir, "library").path)
            .also {
                library = it
                val app = context.applicationContext
                SyncRequests.onLibraryChanged(app) { changed(app) }
                changed(context)
            }

    /** The library was changed here (an import, an edit, a deletion): read it again, and sync the change if signed in. */
    fun edited(context: Context) {
        changed(context)
        SyncRequests.soon(context.applicationContext)
    }

    /** Calls [listener] on the main thread after each change, until the returned function is called. */
    fun onChange(listener: () -> Unit): () -> Unit {
        listeners.add(listener)
        return { listeners.remove(listener) }
    }

    /** The library changed (here, or by a sync round): read the list again and tell the listeners. */
    fun changed(context: Context) {
        val lib = get(context)
        io.execute {
            try {
                folders = lib.folders()
                snippets = lib.snippets()
                problem = null
            } catch (t: Throwable) {
                Log.e(TAG, "the library could not be read", t)
                problem = t.message ?: t.javaClass.simpleName
            }
            main.post { listeners.forEach { it() } }
        }
    }

    /** Builds an engine over the library on [io], and hands it over on the main thread (null if it failed). */
    fun engine(context: Context, ready: (ImeEngine?) -> Unit) {
        val lib = get(context)
        io.execute {
            val built = try {
                ImeEngine.fromLibrary(lib, Plan.onLimit(context))
            } catch (t: Throwable) {
                Log.e(TAG, "the engine did not load", t)
                null
            }
            main.post { ready(built) }
        }
    }

    /** Makes [engine] read the library again, on [io]. Typing in progress is kept; on a failure it keeps its snippets. */
    fun reload(context: Context, engine: ImeEngine) {
        val lib = get(context)
        io.execute {
            try {
                engine.reload(lib, Plan.onLimit(context))
            } catch (t: Throwable) {
                Log.e(TAG, "the engine could not read the library again; it keeps its snippets", t)
            }
        }
    }
}
