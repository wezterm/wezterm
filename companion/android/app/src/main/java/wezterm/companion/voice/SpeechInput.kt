package wezterm.companion.voice

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext

/**
 * Speech to text using the platform recognizer, with live partial
 * results so that the user sees what is being understood.
 */
class SpeechInput(private val context: Context) {
    enum class State { Idle, Listening, Processing }

    var state by mutableStateOf(State.Idle)
        private set
    /** Words recognized so far in the current utterance */
    var partial by mutableStateOf("")
        private set
    /** Microphone input level in the range 0..1, for a visual cue */
    var level by mutableFloatStateOf(0f)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    val isAvailable: Boolean = SpeechRecognizer.isRecognitionAvailable(context)
    private var recognizer: SpeechRecognizer? = null

    fun start(onFinal: (String) -> Unit) {
        if (state != State.Idle) return
        error = null
        partial = ""
        val recognizer = recognizer ?: SpeechRecognizer.createSpeechRecognizer(context).also {
            recognizer = it
        }
        recognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {
                state = State.Listening
            }

            override fun onBeginningOfSpeech() {}

            override fun onRmsChanged(rmsdB: Float) {
                // Typical values range from -2 to 10
                level = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
            }

            override fun onBufferReceived(buffer: ByteArray?) {}

            override fun onEndOfSpeech() {
                state = State.Processing
                level = 0f
            }

            override fun onError(code: Int) {
                state = State.Idle
                level = 0f
                error = when (code) {
                    SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT ->
                        "Didn't catch that"
                    SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT ->
                        "Speech recognition needs a network connection"
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS ->
                        "Microphone permission is required"
                    SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "The recognizer is busy"
                    else -> "Speech recognition failed ($code)"
                }
            }

            override fun onResults(results: Bundle?) {
                state = State.Idle
                level = 0f
                val text = results
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    .orEmpty()
                partial = ""
                if (text.isNotBlank()) onFinal(text)
            }

            override fun onPartialResults(partialResults: Bundle?) {
                partialResults
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    ?.let { partial = it }
            }

            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        state = State.Listening
        recognizer.startListening(recognizerIntent())
    }

    /** Stops listening and delivers what was heard so far */
    fun stop() {
        if (state == State.Listening) {
            recognizer?.stopListening()
            state = State.Processing
        }
    }

    fun cancel() {
        recognizer?.cancel()
        state = State.Idle
        partial = ""
        level = 0f
    }

    fun clearError() {
        error = null
    }

    fun destroy() {
        recognizer?.destroy()
        recognizer = null
    }

    companion object {
        fun recognizerIntent(): Intent =
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
                putExtra(RecognizerIntent.EXTRA_PROMPT, "Speak your reply")
            }
    }
}

@Composable
fun rememberSpeechInput(): SpeechInput {
    val context = LocalContext.current
    val input = remember { SpeechInput(context) }
    DisposableEffect(input) { onDispose { input.destroy() } }
    return input
}
