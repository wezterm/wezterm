package wezterm.companion.ui

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.runtime.snapshotFlow
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import wezterm.companion.CompanionApp
import wezterm.companion.core.CertificateInfo
import wezterm.companion.core.KeyInfo
import wezterm.companion.core.certificateMatchesKey
import wezterm.companion.core.generateSshKey
import wezterm.companion.core.inspectCertificate
import wezterm.companion.core.PassphraseStatus
import wezterm.companion.core.inspectPrivateKey
import wezterm.companion.data.Profile
import wezterm.companion.data.SecretBox
import wezterm.companion.service.MonitorService
import wezterm.companion.ui.theme.TerminalFont
import java.text.DateFormat
import java.util.Date

private enum class PasteTarget { Key, Certificate }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ProfileEditScreen(profileId: String?, onDone: () -> Unit) {
    val context = LocalContext.current
    val app = context.applicationContext as CompanionApp
    val existing = remember(profileId) { profileId?.let(app.profiles::get) }
    val scope = rememberCoroutineScope()
    val snackbar = remember { SnackbarHostState() }
    val clipboard = LocalClipboard.current

    var name by rememberSaveable { mutableStateOf(existing?.name.orEmpty()) }
    var host by rememberSaveable { mutableStateOf(existing?.host.orEmpty()) }
    var port by rememberSaveable { mutableStateOf((existing?.port ?: 22).toString()) }
    var username by rememberSaveable { mutableStateOf(existing?.username.orEmpty()) }
    var privateKey by rememberSaveable { mutableStateOf(existing?.encryptedPrivateKey?.let(::decryptOrEmpty).orEmpty()) }
    var passphrase by rememberSaveable { mutableStateOf(existing?.encryptedPassphrase?.let(::decryptOrEmpty).orEmpty()) }
    var certificate by rememberSaveable { mutableStateOf(existing?.certificate.orEmpty()) }
    var password by rememberSaveable { mutableStateOf(existing?.encryptedPassword?.let(::decryptOrEmpty).orEmpty()) }
    var weztermPath by rememberSaveable { mutableStateOf(existing?.remoteWeztermPath.orEmpty()) }
    var preferMux by rememberSaveable { mutableStateOf(existing?.preferMux ?: false) }
    var enabled by rememberSaveable { mutableStateOf(existing?.enabled ?: true) }
    var idleSecs by rememberSaveable { mutableStateOf((existing?.idleAfterSecs ?: Profile.DEFAULT_IDLE_SECS).toString()) }
    var suppressSecs by rememberSaveable { mutableStateOf((existing?.suppressWhenActiveSecs ?: Profile.DEFAULT_SUPPRESS_SECS).toString()) }

    // The key file the current key was imported from, if any, which the
    // user may have deleted once the key is saved (encrypted) in the app
    var importedKeyUri by rememberSaveable { mutableStateOf<Uri?>(null) }
    val importedKey = remember(importedKeyUri) { importedKeyUri?.let { PickedDocument.describe(context, it) } }
    var deleteImportedKey by rememberSaveable { mutableStateOf(false) }

    var keyInfo by remember { mutableStateOf<KeyInfo?>(null) }
    var keyError by remember { mutableStateOf<String?>(null) }
    var certInfo by remember { mutableStateOf<CertificateInfo?>(null) }
    var certError by remember { mutableStateOf<String?>(null) }
    var pasteTarget by remember { mutableStateOf<PasteTarget?>(null) }
    var confirmDelete by remember { mutableStateOf(false) }
    var showErrors by remember { mutableStateOf(false) }

    LaunchedEffect(privateKey, passphrase) {
        if (privateKey.isBlank()) {
            keyInfo = null
            keyError = null
            return@LaunchedEffect
        }
        // Checking a passphrase runs bcrypt, so wait for typing to pause. The
        // previous result stays on screen meanwhile, keeping the field in place.
        if (keyInfo?.encrypted == true) delay(PASSPHRASE_CHECK_DELAY_MS)
        val result = withContext(Dispatchers.Default) {
            runCatching { inspectPrivateKey(privateKey, passphrase.ifBlank { null }) }
        }
        keyInfo = result.getOrNull()
        keyError = result.exceptionOrNull()?.let { it.message ?: "Not a valid private key" }
    }
    LaunchedEffect(certificate, privateKey) {
        certInfo = null
        certError = null
        if (certificate.isNotBlank()) {
            withContext(Dispatchers.Default) {
                try {
                    val info = inspectCertificate(certificate)
                    certInfo = info
                    val now = System.currentTimeMillis() / 1000
                    certError = when {
                        privateKey.isNotBlank() && runCatching { certificateMatchesKey(privateKey, certificate) }.getOrDefault(true) == false ->
                            "This certificate is for a different key"
                        info.validBeforeSecs.toLong() in 1 until now -> "This certificate has expired"
                        info.validAfterSecs.toLong() > now -> "This certificate is not valid yet"
                        username.isNotBlank() && info.principals.isNotEmpty() && username.trim() !in info.principals ->
                            "The certificate is not valid for user \"${username.trim()}\""
                        else -> null
                    }
                } catch (e: Exception) {
                    certError = e.message
                }
            }
        }
    }

    fun readDocument(uri: Uri): String? = try {
        context.contentResolver.openInputStream(uri)?.use { stream ->
            // Bounded read: key files are small, anything big is the wrong file
            val buffer = java.io.ByteArrayOutputStream()
            val chunk = ByteArray(8192)
            while (buffer.size() <= MAX_KEY_FILE_BYTES) {
                val n = stream.read(chunk)
                if (n < 0) break
                buffer.write(chunk, 0, n)
            }
            if (buffer.size() > MAX_KEY_FILE_BYTES) null else buffer.toByteArray().decodeToString()
        }
    } catch (e: Exception) {
        null
    }

    val importKey = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        readDocument(uri)?.let {
            privateKey = it.trim()
            importedKeyUri = uri
            deleteImportedKey = false
        } ?: scope.launch { snackbar.showSnackbar("Couldn't read that file") }
    }
    val importCert = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        uri ?: return@rememberLauncherForActivityResult
        readDocument(uri)?.let { certificate = it.trim() }
            ?: scope.launch { snackbar.showSnackbar("Couldn't read that file") }
    }

    val portNumber = port.toIntOrNull()
    val errors = buildMap {
        if (host.isBlank()) put("host", "Required")
        if (portNumber == null || portNumber !in 1..65535) put("port", "1–65535")
        if (username.isBlank()) put("username", "Required")
        if (privateKey.isBlank()) put("key", "A private key is required")
        else if (keyError != null) put("key", keyError!!)
        when (keyInfo?.passphrase) {
            PassphraseStatus.MISSING -> put("passphrase", "Enter the passphrase for this key")
            PassphraseStatus.WRONG -> put("passphrase", "This passphrase doesn't unlock the key")
            else -> {}
        }
        if (idleSecs.toIntOrNull()?.takeIf { it >= 0 } == null) put("idle", "Seconds, 0 to disable")
        if (suppressSecs.toIntOrNull()?.takeIf { it >= 0 } == null) put("suppress", "Seconds, 0 to disable")
    }

    fun save() {
        showErrors = true
        if (errors.isNotEmpty()) {
            scope.launch { snackbar.showSnackbar("Please fix the highlighted fields") }
            return
        }
        scope.launch {
            val profile = (existing ?: Profile()).copy(
                name = name.trim(),
                host = host.trim(),
                port = portNumber!!,
                username = username.trim(),
                encryptedPrivateKey = SecretBox.encrypt(privateKey.trim()),
                encryptedPassphrase = passphrase.takeIf { it.isNotEmpty() }?.let(SecretBox::encrypt),
                certificate = certificate.trim().ifEmpty { null },
                encryptedPassword = password.takeIf { it.isNotEmpty() }?.let(SecretBox::encrypt),
                remoteWeztermPath = weztermPath.trim(),
                preferMux = preferMux,
                enabled = enabled,
                idleAfterSecs = idleSecs.toInt(),
                suppressWhenActiveSecs = suppressSecs.toInt(),
            )
            app.profiles.upsert(profile)
            // Only now that the key is saved is the file no longer needed
            importedKey?.takeIf { deleteImportedKey }?.let { file ->
                val message = if (file.delete(context)) "Deleted ${file.name}"
                else "Couldn't delete ${file.name}. Delete it in your Files app."
                Toast.makeText(context, message, Toast.LENGTH_LONG).show()
            }
            MonitorService.startIfNeeded(context)
            onDone()
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (existing == null) "Add computer" else "Edit computer") },
                navigationIcon = {
                    IconButton(onClick = onDone) {
                        Icon(Icons.AutoMirrored.Outlined.ArrowBack, contentDescription = "Back")
                    }
                },
                actions = {
                    if (existing != null) {
                        IconButton(onClick = { confirmDelete = true }) {
                            Icon(Icons.Outlined.Delete, contentDescription = "Delete")
                        }
                    }
                    TextButton(onClick = ::save) { Text("Save") }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { padding ->
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp)
                .navigationBarsPadding()
        ) {
            SectionHeader("Computer")
            Field("Name", name, { name = it }, placeholder = "e.g. Work laptop")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Field(
                    "Host", host, { host = it },
                    modifier = Modifier.weight(1f),
                    placeholder = "hostname or IP",
                    error = errors["host"].takeIf { showErrors },
                    keyboardType = KeyboardType.Uri,
                )
                Field(
                    "Port", port, { port = it.filter(Char::isDigit) },
                    modifier = Modifier.width(96.dp),
                    error = errors["port"].takeIf { showErrors },
                    keyboardType = KeyboardType.Number,
                )
            }
            Field(
                "Username", username, { username = it },
                error = errors["username"].takeIf { showErrors },
                keyboardType = KeyboardType.Ascii,
            )

            SectionHeader("Private key")
            KeySummary(keyInfo, keyError ?: errors["key"].takeIf { showErrors && privateKey.isBlank() })
            Spacer(Modifier.height(8.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = {
                    val generated = generateSshKey("${username.ifBlank { "me" }}@wezterm-companion")
                    privateKey = generated.privateKey
                    importedKeyUri = null
                    passphrase = ""
                    certificate = ""
                }) { Text("Generate") }
                OutlinedButton(onClick = { importKey.launch(arrayOf("*/*")) }) { Text("Import") }
                OutlinedButton(onClick = { pasteTarget = PasteTarget.Key }) { Text("Paste") }
            }
            importedKey?.let { file ->
                ImportedKeyFile(file, deleteImportedKey) { deleteImportedKey = it }
            }
            if (keyInfo?.encrypted == true) {
                val status = keyInfo?.passphrase
                SecretField(
                    "Key passphrase", passphrase, { passphrase = it },
                    supporting = if (status == PassphraseStatus.CORRECT) "Unlocks this key" else "This key is encrypted",
                    // Don't flag a missing passphrase until Save, but do flag a wrong one
                    error = errors["passphrase"].takeIf { showErrors || status == PassphraseStatus.WRONG },
                )
            }
            keyInfo?.let { info ->
                Spacer(Modifier.height(12.dp))
                Text("Public key", style = MaterialTheme.typography.labelLarge)
                Text(
                    "Add it to ~/.ssh/authorized_keys on the computer, or sign it with your SSH " +
                        "certificate authority: ssh-keygen -s CA_KEY -I phone -n USER key.pub",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(6.dp))
                MonoBox(info.publicKey)
                Row {
                    TextButton(onClick = {
                        scope.launch {
                            clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Public key", info.publicKey)))
                        }
                    }) {
                        Icon(Icons.Outlined.ContentCopy, contentDescription = null)
                        Spacer(Modifier.width(6.dp))
                        Text("Copy")
                    }
                    TextButton(onClick = { sharePublicKey(context, info.publicKey) }) {
                        Icon(Icons.Outlined.Share, contentDescription = null)
                        Spacer(Modifier.width(6.dp))
                        Text("Share")
                    }
                }
            }

            SectionHeader("Certificate (optional)")
            Text(
                "An OpenSSH user certificate for this key, signed by a CA listed in the " +
                    "server's TrustedUserCAKeys.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(8.dp))
            CertificateSummary(certInfo, certError)
            Spacer(Modifier.height(8.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { importCert.launch(arrayOf("*/*")) }) { Text("Import") }
                OutlinedButton(onClick = { pasteTarget = PasteTarget.Certificate }) { Text("Paste") }
                if (certificate.isNotBlank()) {
                    TextButton(onClick = { certificate = "" }) { Text("Remove") }
                }
            }

            SectionHeader("Monitoring")
            SwitchRow("Monitor this computer", enabled) { enabled = it }
            Field(
                "Notify when quiet for (seconds)", idleSecs, { idleSecs = it.filter(Char::isDigit) },
                supporting = "After a busy period, e.g. when an agent finishes. 0 disables.",
                error = errors["idle"].takeIf { showErrors },
                keyboardType = KeyboardType.Number,
            )
            Field(
                "Hold notifications while typing (seconds)", suppressSecs, { suppressSecs = it.filter(Char::isDigit) },
                supporting = "No notifications while you typed into WezTerm on the computer this recently. 0 disables.",
                error = errors["suppress"].takeIf { showErrors },
                keyboardType = KeyboardType.Number,
            )

            SectionHeader("Advanced")
            Field(
                "Path to wezterm on the computer", weztermPath, { weztermPath = it },
                placeholder = "Detect automatically",
                supporting = "Its mux protocol version must match this app's build.",
            )
            SwitchRow(
                "Prefer a mux server",
                preferMux,
                supporting = "Connect to wezterm-mux-server instead of the running WezTerm window",
            ) { preferMux = it }
            SecretField("Password (if the server asks for one)", password, { password = it })
            if (existing != null) {
                Spacer(Modifier.height(12.dp))
                OutlinedButton(onClick = {
                    scope.launch {
                        app.profiles.forgetHostKey(existing.id)
                        app.sessions.session(existing.id)?.reconnectNow()
                        snackbar.showSnackbar("The host key will be verified again on the next connection")
                    }
                }) { Text("Forget saved host key") }
            }
            Spacer(Modifier.height(32.dp))
        }
    }

    pasteTarget?.let { target ->
        PasteDialog(
            title = if (target == PasteTarget.Key) "Paste private key" else "Paste certificate",
            placeholder = if (target == PasteTarget.Key) "-----BEGIN OPENSSH PRIVATE KEY-----" else "ssh-ed25519-cert-v01@openssh.com AAAA…",
            onDismiss = { pasteTarget = null },
            onConfirm = { value ->
                if (target == PasteTarget.Key) {
                    privateKey = value.trim()
                    importedKeyUri = null
                } else {
                    certificate = value.trim()
                }
                pasteTarget = null
            },
        )
    }

    if (confirmDelete && existing != null) {
        AlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text("Delete ${existing.displayName}?") },
            text = { Text("Its key, certificate and saved host key are removed from this phone.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmDelete = false
                    scope.launch {
                        app.profiles.delete(existing.id)
                        onDone()
                    }
                }) { Text("Delete") }
            },
            dismissButton = { TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }
}

private const val MAX_KEY_FILE_BYTES = 64 * 1024
private const val PASSPHRASE_CHECK_DELAY_MS = 300L

private fun decryptOrEmpty(sealed: String): String = runCatching { SecretBox.decrypt(sealed) }.getOrDefault("")

private fun sharePublicKey(context: Context, publicKey: String) {
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/plain"
        putExtra(Intent.EXTRA_TEXT, publicKey)
        putExtra(Intent.EXTRA_SUBJECT, "WezTerm Companion public key")
    }
    context.startActivity(Intent.createChooser(send, "Share public key"))
}

private fun formatEpoch(secs: Long): String =
    DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(secs * 1000))

@Composable
private fun KeySummary(info: KeyInfo?, error: String?) {
    when {
        error != null -> Text(error, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium)
        info != null -> Column {
            Text(info.algorithm.uppercase(), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
            Text(
                info.fingerprint,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = TerminalFont,
                maxLines = 1,
                autoSize = TextAutoSize.StepBased(minFontSize = 8.sp, maxFontSize = 12.sp),
            )
        }
        else -> Text(
            "No key yet. Generate one on this phone, or import an existing OpenSSH private key.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun CertificateSummary(info: CertificateInfo?, error: String?) {
    if (info == null && error == null) {
        Text("No certificate", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        return
    }
    Column {
        info?.let {
            Text("Key ID: ${it.keyId}", style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.SemiBold)
            Text(
                "Principals: ${it.principals.joinToString().ifEmpty { "any" }}",
                style = MaterialTheme.typography.bodySmall,
            )
            val until = it.validBeforeSecs.toLong()
            Text(
                if (until == -1L || until.toULong() == ULong.MAX_VALUE) "Never expires" else "Valid until ${formatEpoch(until)}",
                style = MaterialTheme.typography.bodySmall,
            )
            Text("Signed by CA", style = MaterialTheme.typography.bodySmall)
            // Shrink rather than wrap: a fingerprint is compared as a whole
            Text(
                it.caFingerprint,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = TerminalFont,
                maxLines = 1,
                autoSize = TextAutoSize.StepBased(minFontSize = 8.sp, maxFontSize = 12.sp),
            )
        }
        error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
    }
}

@Composable
private fun MonoBox(text: String) {
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHighest,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(text, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall, fontFamily = TerminalFont)
    }
}

@Composable
private fun Field(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    supporting: String? = null,
    error: String? = null,
    keyboardType: KeyboardType = KeyboardType.Text,
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        supportingText = (error ?: supporting)?.let { { Text(it) } },
        isError = error != null,
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType, autoCorrectEnabled = false),
        modifier = modifier.fillMaxWidth().padding(bottom = 4.dp),
    )
}

/**
 * Offers to delete the file a key was imported from. The key is stored
 * encrypted in the app, so a copy left in Downloads is only a risk.
 */
@Composable
private fun ImportedKeyFile(file: PickedDocument, delete: Boolean, onDeleteChange: (Boolean) -> Unit) {
    if (!file.deletable) {
        Text(
            "Imported from ${file.name}. The key is stored encrypted in this app, so you can " +
                "delete that file in your Files app once you've saved.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = 8.dp),
        )
        return
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 8.dp)
            .toggleable(value = delete, role = Role.Checkbox, onValueChange = onDeleteChange),
    ) {
        Checkbox(checked = delete, onCheckedChange = null)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text("Delete ${file.name} after saving", style = MaterialTheme.typography.bodyLarge)
            Text(
                "The key is stored encrypted in this app, so the file isn't needed. " +
                    "Keep it if you use it elsewhere.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun SecretField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    supporting: String? = null,
    error: String? = null,
) {
    val state = rememberTextFieldState(value)
    val currentOnValueChange by rememberUpdatedState(onValueChange)
    // The last text the two sides agreed on. An incoming value equal to it is
    // only our own edit coming back, possibly after newer keystrokes, and must
    // not overwrite them.
    var synced by remember { mutableStateOf(value) }
    LaunchedEffect(state) {
        snapshotFlow { state.text.toString() }.collect {
            if (it != synced) {
                synced = it
                currentOnValueChange(it)
            }
        }
    }
    // Keep in step with changes made elsewhere, e.g. generating a new key
    LaunchedEffect(value) {
        if (value != synced) {
            synced = value
            state.setTextAndPlaceCursorAtEnd(value)
        }
    }
    var visible by remember { mutableStateOf(false) }
    OutlinedSecureTextField(
        state = state,
        label = { Text(label) },
        supportingText = (error ?: supporting)?.let { { Text(it) } },
        isError = error != null,
        textObfuscationMode = if (visible) TextObfuscationMode.Visible else TextObfuscationMode.RevealLastTyped,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
        trailingIcon = {
            IconButton(onClick = { visible = !visible }) {
                Icon(
                    if (visible) Icons.Outlined.VisibilityOff else Icons.Outlined.Visibility,
                    contentDescription = if (visible) "Hide" else "Show",
                )
            }
        },
        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
    )
}

@Composable
private fun SwitchRow(label: String, checked: Boolean, supporting: String? = null, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(label, style = MaterialTheme.typography.bodyLarge)
            supporting?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Spacer(Modifier.width(12.dp))
        Switch(checked = checked, onCheckedChange = onChange)
    }
}

@Composable
private fun PasteDialog(title: String, placeholder: String, onDismiss: () -> Unit, onConfirm: (String) -> Unit) {
    var value by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            OutlinedTextField(
                value = value,
                onValueChange = { value = it },
                placeholder = { Text(placeholder, fontFamily = TerminalFont) },
                textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = TerminalFont),
                modifier = Modifier.fillMaxWidth().heightIn(min = 160.dp),
            )
        },
        confirmButton = { TextButton(onClick = { onConfirm(value) }, enabled = value.isNotBlank()) { Text("Use") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
