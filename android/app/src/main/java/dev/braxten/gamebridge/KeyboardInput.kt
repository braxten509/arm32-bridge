// The phone's keyboard for an iPhone game's text boxes, including CJK/swipe composing text.
// Used by IosGameActivity.kt. Uses Android's InputConnection and IosKeyboardNatives.
// Main parts: IosKeyboardNatives, onCreateInputConnection (composing, selection, and text queries),
// key (hardware keys), show (opens or closes it), and follow (tells how far up the keyboard reaches).

package dev.braxten.gamebridge

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedText
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.view.inputmethod.SurroundingText
import java.io.ByteArrayInputStream
import java.io.DataInputStream
import java.nio.charset.StandardCharsets

/** Native callbacks owned by `ios/src/loader/java_text.rs`; only called once `IosGameActivity` has loaded the engine. */
internal object IosKeyboardNatives {
    external fun commitText(
        text: String,
        newCursorPosition: Int,
    )

    external fun setComposingText(
        text: String,
        newCursorPosition: Int,
    )

    external fun finishComposingText()

    external fun setSelection(
        start: Int,
        end: Int,
    )

    external fun setComposingRegion(
        start: Int,
        end: Int,
    )

    external fun snapshot(): ByteArray?
}

/**
 * The phone's keyboard for an iPhone game's text fields: an invisible view that forwards typed
 * letters, composing text (Japanese, Chinese, Korean, swipe typing), selection updates, and
 * surrounding text queries to the active iOS responder (`ios/src/apple/screens/typing.rs`).
 */
class KeyboardInput(
    context: Context,
    private val typed: (String) -> Unit,
    private val deleted: (Int, Int, Boolean) -> Unit,
    private val isStarted: () -> Boolean = { true },
) : View(context) {
    private class Snapshot(
        val text: String? = null,
        val known: Boolean = false,
        val supportsTextInput: Boolean = false,
        val secure: Boolean = false,
        val multiline: Boolean = false,
        val selectionStart: Int = 0,
        val selectionEnd: Int = 0,
        val keyboardType: Int = 0,
        val autocorrectionType: Int = 0,
        val spellCheckingType: Int = 0,
        val autocapitalizationType: Int = 0,
        val returnKeyType: Int = 0,
        val contentType: String = "",
    )

    init {
        isFocusable = true
        isFocusableInTouchMode = true
    }

    override fun onCheckIsTextEditor() = true

    private fun readSnapshot(): Snapshot {
        if (!isStarted()) return Snapshot()
        val raw = IosKeyboardNatives.snapshot() ?: return Snapshot()
        if (raw.size < 48) return Snapshot()
        val input = DataInputStream(ByteArrayInputStream(raw))
        val flags = input.readInt()
        val known = (flags and 1) != 0
        val supportsTextInput = (flags and 2) != 0
        val secure = (flags and 4) != 0
        val multiline = (flags and 8) != 0
        val selectionStart = input.readInt()
        val selectionEnd = input.readInt()
        input.readInt() // markedStart
        input.readInt() // markedEnd
        val keyboardType = input.readInt()
        val autocorrectionType = input.readInt()
        val spellCheckingType = input.readInt()
        val autocapitalizationType = input.readInt()
        val returnKeyType = input.readInt()
        val contentTypeLength = input.readInt().coerceAtLeast(0)
        val contentBytes = ByteArray(contentTypeLength)
        input.readFully(contentBytes)
        val contentType = String(contentBytes, StandardCharsets.UTF_8)
        val textUnits = input.readInt().coerceAtLeast(0)
        val text =
            if (!secure && known) {
                val chars = CharArray(textUnits)
                for (index in 0 until textUnits) {
                    chars[index] = input.readUnsignedShort().toChar()
                }
                String(chars)
            } else {
                null
            }
        return Snapshot(
            text = text,
            known = !secure && known && text != null,
            supportsTextInput = supportsTextInput,
            secure = secure,
            multiline = multiline,
            selectionStart = if (!secure && known) selectionStart else 0,
            selectionEnd = if (!secure && known) selectionEnd else 0,
            keyboardType = keyboardType,
            autocorrectionType = autocorrectionType,
            spellCheckingType = spellCheckingType,
            autocapitalizationType = autocapitalizationType,
            returnKeyType = returnKeyType,
            contentType = contentType,
        )
    }

    private fun inputTypeFor(snapshot: Snapshot): Int {
        if (snapshot.secure) {
            return if (snapshot.keyboardType == 4 || snapshot.keyboardType == 11) {
                InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD
            } else {
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            }
        }
        if (!snapshot.supportsTextInput) {
            return InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or
                InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        }
        val content = snapshot.contentType.lowercase()
        var type =
            when (snapshot.keyboardType) {
                3 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
                4, 11 -> InputType.TYPE_CLASS_NUMBER
                5 -> InputType.TYPE_CLASS_PHONE
                6 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PERSON_NAME
                7 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
                8 -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
                9 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_SHORT_MESSAGE
                10 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_WEB_EDIT_TEXT
                else -> InputType.TYPE_CLASS_TEXT
            }
        if (snapshot.keyboardType == 0 && content.isNotEmpty()) {
            type =
                when (content) {
                    "password", "new-password" -> {
                        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
                    }

                    "email" -> {
                        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
                    }

                    "url" -> {
                        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
                    }

                    "tel" -> {
                        InputType.TYPE_CLASS_PHONE
                    }

                    "name", "given-name", "family-name", "additional-name", "nickname" -> {
                        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PERSON_NAME
                    }

                    "street-address", "address-line1", "address-line2", "postal-code" -> {
                        InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_POSTAL_ADDRESS
                    }

                    "cc-number", "cc-csc" -> {
                        InputType.TYPE_CLASS_NUMBER
                    }

                    else -> {
                        type
                    }
                }
        }
        if ((type and InputType.TYPE_MASK_CLASS) == InputType.TYPE_CLASS_TEXT) {
            val variation = type and InputType.TYPE_MASK_VARIATION
            if (snapshot.multiline) {
                type = type or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            }
            val noSuggestions =
                snapshot.autocorrectionType == 1 ||
                    (snapshot.spellCheckingType == 1 && snapshot.autocorrectionType != 2) ||
                    content == "one-time-code" ||
                    content == "username"
            if (noSuggestions) {
                type = type or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            } else if (snapshot.autocorrectionType == 2 || snapshot.spellCheckingType == 2) {
                type = type or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT
            }
            val allowsCaps =
                variation != InputType.TYPE_TEXT_VARIATION_URI &&
                    variation != InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS &&
                    variation != InputType.TYPE_TEXT_VARIATION_PASSWORD
            if (allowsCaps) {
                type =
                    when (snapshot.autocapitalizationType) {
                        1 -> type or InputType.TYPE_TEXT_FLAG_CAP_WORDS
                        2 -> type or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                        3 -> type or InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
                        else -> type
                    }
            }
        }
        return type
    }

    private fun imeOptionsFor(snapshot: Snapshot): Int {
        val action =
            when (snapshot.returnKeyType) {
                1, 3, 5, 10 -> EditorInfo.IME_ACTION_GO
                2, 6, 8 -> EditorInfo.IME_ACTION_SEARCH
                4, 11 -> EditorInfo.IME_ACTION_NEXT
                7 -> EditorInfo.IME_ACTION_SEND
                9 -> EditorInfo.IME_ACTION_DONE
                else -> if (snapshot.multiline) EditorInfo.IME_ACTION_NONE else EditorInfo.IME_ACTION_DONE
            }
        return action or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
    }

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        val snapshot = readSnapshot()
        info.inputType = inputTypeFor(snapshot)
        info.imeOptions = imeOptionsFor(snapshot)
        if (!snapshot.secure && snapshot.known && snapshot.text != null) {
            val length = snapshot.text.length
            val start = snapshot.selectionStart.coerceIn(0, length)
            val end = snapshot.selectionEnd.coerceIn(start, length)
            info.initialSelStart = start
            info.initialSelEnd = end
            info.setInitialSurroundingText(snapshot.text)
        }
        return object : BaseInputConnection(this, false) {
            override fun commitText(
                text: CharSequence,
                newCursorPosition: Int,
            ): Boolean {
                if (isStarted()) IosKeyboardNatives.commitText(text.toString(), newCursorPosition)
                return true
            }

            override fun setComposingText(
                text: CharSequence,
                newCursorPosition: Int,
            ): Boolean {
                if (isStarted()) IosKeyboardNatives.setComposingText(text.toString(), newCursorPosition)
                return true
            }

            override fun finishComposingText(): Boolean {
                if (isStarted()) IosKeyboardNatives.finishComposingText()
                return true
            }

            override fun setSelection(
                start: Int,
                end: Int,
            ): Boolean {
                if (isStarted()) IosKeyboardNatives.setSelection(start, end)
                return true
            }

            override fun setComposingRegion(
                start: Int,
                end: Int,
            ): Boolean {
                if (isStarted()) IosKeyboardNatives.setComposingRegion(start, end)
                return true
            }

            override fun deleteSurroundingText(
                before: Int,
                after: Int,
            ): Boolean {
                deleted(before, after, false)
                return true
            }

            override fun deleteSurroundingTextInCodePoints(
                before: Int,
                after: Int,
            ): Boolean {
                deleted(before, after, true)
                return true
            }

            override fun getTextBeforeCursor(
                length: Int,
                flags: Int,
            ): CharSequence? {
                if (length < 0) return null
                val current = readSnapshot()
                if (current.secure || !current.known) return null
                val text = current.text ?: return null
                val end = current.selectionStart.coerceIn(0, text.length)
                val start = (end - length).coerceAtLeast(0)
                return text.substring(start, end)
            }

            override fun getTextAfterCursor(
                length: Int,
                flags: Int,
            ): CharSequence? {
                if (length < 0) return null
                val current = readSnapshot()
                if (current.secure || !current.known) return null
                val text = current.text ?: return null
                val start = current.selectionEnd.coerceIn(0, text.length)
                val end = (start + length).coerceAtMost(text.length)
                return text.substring(start, end)
            }

            override fun getSelectedText(flags: Int): CharSequence? {
                val current = readSnapshot()
                if (current.secure || !current.known) return null
                val text = current.text ?: return null
                val start = current.selectionStart.coerceIn(0, text.length)
                val end = current.selectionEnd.coerceIn(start, text.length)
                if (start == end) return null
                return text.substring(start, end)
            }

            override fun getSurroundingText(
                beforeLength: Int,
                afterLength: Int,
                flags: Int,
            ): SurroundingText? {
                if (beforeLength < 0 || afterLength < 0) return null
                val current = readSnapshot()
                if (current.secure || !current.known) return null
                val text = current.text ?: return null
                val selectionStart = current.selectionStart.coerceIn(0, text.length)
                val selectionEnd = current.selectionEnd.coerceIn(selectionStart, text.length)
                val start = (selectionStart - beforeLength).coerceAtLeast(0)
                val end = (selectionEnd + afterLength).coerceAtMost(text.length)
                return SurroundingText(
                    text.substring(start, end),
                    selectionStart - start,
                    selectionEnd - start,
                    start,
                )
            }

            override fun getExtractedText(
                request: ExtractedTextRequest?,
                flags: Int,
            ): ExtractedText? {
                val current = readSnapshot()
                if (current.secure || !current.known) return null
                val text = current.text ?: return null
                val selectionStart = current.selectionStart.coerceIn(0, text.length)
                val selectionEnd = current.selectionEnd.coerceIn(selectionStart, text.length)
                return ExtractedText().apply {
                    this.text = text
                    startOffset = 0
                    this.selectionStart = selectionStart
                    this.selectionEnd = selectionEnd
                }
            }

            override fun performEditorAction(action: Int): Boolean {
                typed("\n")
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (event.action == KeyEvent.ACTION_DOWN) key(event)
                return true
            }
        }
    }

    /** A key press from the on-screen keyboard or a real one. */
    private fun key(event: KeyEvent): Boolean {
        when (event.keyCode) {
            KeyEvent.KEYCODE_DEL -> {
                typed("\b")
            }

            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> {
                typed("\n")
            }

            else -> {
                val letter = event.unicodeChar
                if (letter == 0) return false
                typed(String(Character.toChars(letter)))
            }
        }
        return true
    }

    override fun onKeyDown(
        keyCode: Int,
        event: KeyEvent,
    ) = key(event) || super.onKeyDown(keyCode, event)

    /** Reports the top edge in pixels of [screen], or -1 when Android dismisses the keyboard. */
    fun follow(
        screen: View,
        reached: (Int) -> Unit,
    ) {
        var lastTop = -1
        screen.setOnApplyWindowInsetsListener { view, insets ->
            val keyboard = WindowInsets.Type.ime()
            val covered = insets.getInsets(keyboard).bottom
            val top =
                when {
                    !insets.isVisible(keyboard) -> -1
                    covered in 1..view.height -> view.height - covered
                    else -> lastTop
                }
            if (top != lastTop) {
                lastTop = top
                reached(top)
            }
            view.onApplyWindowInsets(insets)
        }
    }

    /** The game started (true) or stopped (false) editing text. */
    fun show(up: Boolean) {
        val keyboard = context.getSystemService(InputMethodManager::class.java)
        if (up) {
            requestFocus()
            keyboard.restartInput(this)
            keyboard.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
        } else {
            keyboard.hideSoftInputFromWindow(windowToken, 0)
            clearFocus()
        }
    }
}
