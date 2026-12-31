package com.conduit.companion

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.provider.ContactsContract
import android.provider.ContactsContract.CommonDataKinds.Phone
import android.telephony.PhoneNumberUtils
import android.telephony.TelephonyManager
import androidx.core.content.ContextCompat
import java.util.Locale

/** One number of a person. No log line can carry it. */
data class PhoneContact(val name: String, val number: String, val kind: String, val isFavourite: Boolean) {
    override fun toString() = "PhoneContact(…)"
}

/** [people] fit what was typed; null: the user hasn't allowed it. */
data class ContactsFound(val people: List<PhoneContact>?) {
    override fun toString() = "ContactsFound(${people?.size ?: "not allowed"})"
}

/** `contacts.find` (`crates/conduit-protocol/src/contacts.rs`). */
object ContactsCodec {
    const val METHOD_FIND = "contacts.find"
    const val MAX_CONTACTS = 50
    private const val MAX_TEXT = 200

    fun decodeQuery(body: ByteArray): Pair<String, Int> {
        val r = WireReader(body)
        return r.string(MAX_TEXT) to r.u8().coerceIn(1, MAX_CONTACTS)
    }

    fun encodeFound(found: ContactsFound): ByteArray {
        val people = found.people.orEmpty().take(MAX_CONTACTS)
        val out = WireWriter(1024).u8(if (found.people == null) 1 else 0).u8(people.size)
        // Three bytes a character at most, or four for a pair of them: the limits of the computer hold.
        for (c in people) out.string(c.name, 480).string(c.number, 160).string(c.kind, 240).bool(c.isFavourite)
        return out.bytes()
    }
}

/** What the phone's list of contacts says, made fit to be shown and called. */
object ContactRules {
    /** A name has no end in some address books. */
    private const val LONGEST = 80

    /**
     * Everybody once with each of their numbers: several accounts keep the same person. [number] writes one as people do
     * in the phone's country.
     */
    fun tidy(found: Sequence<PhoneContact>, limit: Int, number: (String) -> String): List<PhoneContact> {
        val seen = HashSet<Pair<String, String>>()
        return found.mapNotNull { c ->
            val name = plain(c.name).ifEmpty { return@mapNotNull null }
            val dialled = digits(c.number) ?: return@mapNotNull null
            if (!seen.add(name.lowercase(Locale.ROOT) to dialled)) return@mapNotNull null
            PhoneContact(name, number(dialled).take(LONGEST / 2), plain(c.kind), c.isFavourite)
        }.take(limit).toList()
    }

    /**
     * As it is dialled. Null for what no computer may dial: codes with `*` and `#`, an extension after a pause, letters.
     * Numbers that were copied from a chat bring invisible signs along.
     */
    fun digits(number: String): String? {
        val out = StringBuilder()
        for (c in number) {
            val digit = Character.digit(c, 10)
            when {
                digit >= 0 -> out.append(digit)
                (c == '+' || c == '＋') && out.isEmpty() -> out.append('+')
                c.isWhitespace() || c in "-‐‑–./()" || Character.getType(c) == Character.FORMAT.toInt() -> Unit
                else -> return null
            }
        }
        return out.toString().takeIf { s -> s.count { it != '+' } in 3..15 }
    }

    /** One line, without signs that turn the text around it. */
    private fun plain(text: String): String {
        val line = text.map { if (it.isWhitespace()) ' ' else it }
            .filterNot { Character.getType(it) == Character.CONTROL.toInt() || it in '\u202A'..'\u202E' || it in '\u2066'..'\u2069' }
            .joinToString("").trim()
        // Not through the middle of an emoji.
        return if (line.length <= LONGEST) line else line.take(LONGEST).let { if (it.last().isHighSurrogate()) it.dropLast(1) else it }
    }
}

/**
 * Finds people in the phone's contacts for "Call a number" on the computer: the few that fit what is typed there, asked
 * for each time. Has a switch of its own, since Contacts may already be allowed for the name of who is calling.
 */
class ContactsBridge(private val app: Context) {
    private val prefs = app.getSharedPreferences("conduit_prefs", Context.MODE_PRIVATE)

    /** Off until the user switches it on. */
    var enabled: Boolean
        get() = prefs.getBoolean(KEY, false)
        set(v) = prefs.edit().putBoolean(KEY, v).apply()

    val isOn: Boolean
        get() = enabled && ContextCompat.checkSelfPermission(app, Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED

    /** Without [text]: the favourites. */
    fun find(text: String, limit: Int): ContactsFound {
        if (!isOn) return ContactsFound(null)
        val columns = arrayOf(Phone.DISPLAY_NAME_PRIMARY, Phone.NUMBER, Phone.TYPE, Phone.LABEL, Phone.STARRED)
        val typed = text.trim()
        val from = if (typed.isEmpty()) Phone.CONTENT_URI else Uri.withAppendedPath(Phone.CONTENT_FILTER_URI, Uri.encode(typed))
        // A hint only: not every phone's contacts app keeps to it, so the reading stops by itself too.
        val asked = from.buildUpon().appendQueryParameter(ContactsContract.LIMIT_PARAM_KEY, (limit * 4).toString()).build()
        val (where, order) = if (typed.isEmpty()) "${Phone.STARRED}=1" to "${Phone.SORT_KEY_PRIMARY} ASC" else null to null
        // Everything else the computer asks for waits behind this.
        val stop = CancellationSignal()
        val clock = Handler(Looper.getMainLooper())
        clock.postDelayed({ stop.cancel() }, stop, PATIENCE_MS)
        return try {
            val rows = app.contentResolver.query(asked, columns, where, null, order, stop)
                ?: throw DeviceException(Rpc.STATUS_UNAVAILABLE, "contacts")
            rows.use { c ->
                val people = generateSequence { if (c.moveToNext()) c else null }.take(limit * 8).map {
                    val kind = Phone.getTypeLabel(app.resources, it.getInt(2), it.getString(3).orEmpty())
                    PhoneContact(it.getString(0).orEmpty(), it.getString(1).orEmpty(), kind?.toString().orEmpty(), it.getInt(4) != 0)
                }
                ContactsFound(ContactRules.tidy(people, limit, ::readable))
            }
        } catch (_: RuntimeException) {
            // Taken back this moment, too slow, or a contacts app that fails: the message could repeat what was typed.
            throw DeviceException(Rpc.STATUS_UNAVAILABLE, "contacts")
        } finally {
            clock.removeCallbacksAndMessages(stop)
        }
    }

    /** Spaced as people write it in the country the phone is in. */
    private fun readable(number: String): String {
        val phone = app.getSystemService(TelephonyManager::class.java)
        val country = phone?.networkCountryIso?.takeIf { it.isNotBlank() } ?: phone?.simCountryIso.orEmpty()
        return PhoneNumberUtils.formatNumber(number, country.uppercase(Locale.ROOT)) ?: number
    }

    companion object {
        private const val KEY = "contacts_for_computer"
        private const val PATIENCE_MS = 3_000L
    }
}
