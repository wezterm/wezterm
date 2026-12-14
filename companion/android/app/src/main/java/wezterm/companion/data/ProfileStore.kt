package wezterm.companion.data

import android.content.Context
import android.util.AtomicFile
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File

/** Persists connection profiles as JSON in app-private storage. */
class ProfileStore(private val context: Context) {
    @Serializable
    private data class Document(val version: Int = 1, val profiles: List<Profile> = emptyList())

    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val file = AtomicFile(File(context.filesDir, "profiles.json"))
    private val mutex = Mutex()
    private val _profiles = MutableStateFlow(load())
    val profiles: StateFlow<List<Profile>> = _profiles.asStateFlow()

    private fun load(): List<Profile> = try {
        if (file.baseFile.exists()) {
            json.decodeFromString<Document>(file.readFully().decodeToString()).profiles
        } else {
            emptyList()
        }
    } catch (e: Exception) {
        Log.e(TAG, "failed to load profiles", e)
        emptyList()
    }

    fun get(id: String): Profile? = _profiles.value.find { it.id == id }

    suspend fun upsert(profile: Profile) = update { list ->
        if (list.any { it.id == profile.id }) {
            list.map { if (it.id == profile.id) profile else it }
        } else {
            list + profile
        }
    }

    suspend fun delete(id: String) {
        update { list -> list.filterNot { it.id == id } }
        withContext(Dispatchers.IO) { hostDir(id).deleteRecursively() }
    }

    private suspend fun update(transform: (List<Profile>) -> List<Profile>) = mutex.withLock {
        val updated = transform(_profiles.value)
        withContext(Dispatchers.IO) {
            val out = file.startWrite()
            try {
                out.write(json.encodeToString(Document(profiles = updated)).encodeToByteArray())
                file.finishWrite(out)
            } catch (e: Exception) {
                file.failWrite(out)
                throw e
            }
        }
        _profiles.value = updated
    }

    /** Per-profile directory holding the known_hosts file */
    fun hostDir(id: String): File = File(context.filesDir, "hosts/$id")

    fun knownHostsFile(id: String): File = File(hostDir(id), "known_hosts")

    /** Removes the saved host key so that it is verified again */
    suspend fun forgetHostKey(id: String) = withContext(Dispatchers.IO) {
        knownHostsFile(id).delete()
    }

    companion object {
        private const val TAG = "ProfileStore"
    }
}
