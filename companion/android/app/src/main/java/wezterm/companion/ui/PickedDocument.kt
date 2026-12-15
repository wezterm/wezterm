package wezterm.companion.ui

import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.util.Log

/** A file the user picked with the system file picker */
data class PickedDocument(
    val uri: Uri,
    /** The file's name, as the picker showed it */
    val name: String,
    /** Whether the app may delete the file where it is */
    val deletable: Boolean,
) {
    companion object {
        private const val TAG = "PickedDocument"

        /** Looks up the name of the picked file and whether it can be deleted */
        fun describe(context: Context, uri: Uri): PickedDocument {
            var name: String? = null
            var flags = 0
            val isDocument = DocumentsContract.isDocumentUri(context, uri)
            val columns = buildList {
                add(OpenableColumns.DISPLAY_NAME)
                if (isDocument) add(DocumentsContract.Document.COLUMN_FLAGS)
            }.toTypedArray()
            try {
                context.contentResolver.query(uri, columns, null, null, null)?.use { cursor ->
                    if (cursor.moveToFirst()) {
                        name = cursor.getString(0)
                        if (isDocument) flags = cursor.getInt(1)
                    }
                }
            } catch (e: Exception) {
                Log.w(TAG, "couldn't describe $uri", e)
            }
            return PickedDocument(
                uri = uri,
                name = name ?: uri.lastPathSegment ?: "the file",
                deletable = flags and DocumentsContract.Document.FLAG_SUPPORTS_DELETE != 0,
            )
        }
    }

    /** Deletes the file. Returns false if it could not be deleted. */
    fun delete(context: Context): Boolean = try {
        DocumentsContract.deleteDocument(context.contentResolver, uri)
    } catch (e: Exception) {
        Log.w(TAG, "couldn't delete $uri", e)
        false
    }
}
