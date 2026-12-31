package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.File

class ContactsTest {
    private fun golden(name: String) = File("../../crates/conduit-protocol/testdata/contacts.hex").readLines()
        .first { it.startsWith("$name ") }.substringAfter(' ')

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }
    private fun bytes(hex: String) = hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    private fun one(name: String, number: String, kind: String = "", isFavourite: Boolean = false) = PhoneContact(name, number, kind, isFavourite)
    private fun tidy(vararg c: PhoneContact, limit: Int = 20) = ContactRules.tidy(c.asSequence(), limit) { it }

    @Test
    fun `the bytes are the computer's`() {
        assertEquals("añ" to 20, ContactsCodec.decodeQuery(bytes(golden("query"))))
        val found = ContactsFound(listOf(one("Ana Torres", "+34 600 000 001", "Mobile", true), one("आशा", "555-0102")))
        assertEquals(golden("found"), hex(ContactsCodec.encodeFound(found)))
        assertEquals(golden("refused"), hex(ContactsCodec.encodeFound(ContactsFound(null))))
        assertEquals("0000", hex(ContactsCodec.encodeFound(ContactsFound(emptyList()))))
        assertThrows(ProtocolException::class.java) { ContactsCodec.decodeQuery(bytes("0500")) }
        assertEquals(50, ContactsCodec.decodeQuery(bytes("0000ff")).second)
    }

    @Test
    fun `somebody several accounts know is there once`() {
        val found = tidy(one("Ana", "+34 600-000-001", "Mobile"), one("ana ", "+34600000001", "WhatsApp"), one("Ana", "555 0102", "Work"), one("Ben", "555 0102"))
        assertEquals(listOf("Ana" to "+34600000001", "Ana" to "5550102", "Ben" to "5550102"), found.map { it.name to it.number })
        assertEquals("Mobile", found[0].kind)
    }

    @Test
    fun `only what a computer may dial`() {
        for (bad in listOf("*#06#", "*31#5550102", "5550102,,12", "5550102;9", "1-800-FLOWERS", "12", "", "+", "1234567890123456")) {
            assertNull(bad, ContactRules.digits(bad))
        }
        assertEquals("+34600000001", ContactRules.digits("\u202A+34\u00A0600\u202F000\u2011001\u202C"))
        assertEquals("98765", ContactRules.digits("٩٨٧٦٥"))
        assertEquals("0301234", ContactRules.digits("(030) 12/34"))
        assertEquals(emptyList<PhoneContact>(), tidy(one("Voicemail", "*86"), one(" ", "5550102")))
    }

    @Test
    fun `a name can't break the line or turn the text around`() {
        assertEquals("Ana Torres", tidy(one("Ana\nTorres\u202E\u0007", "5550102"))[0].name)
        val long = tidy(one("a".repeat(79) + "😀😀", "5550102"))[0].name
        assertEquals("a".repeat(79), long)
        // As long as a name may get, in the letters that take the most room.
        ContactsCodec.encodeFound(ContactsFound(List(50) { one("आ".repeat(80), "1".repeat(40), "आ".repeat(80)) }))
    }

    @Test
    fun `reading stops at the limit`() {
        var read = 0
        val endless = generateSequence { read++; one("Name $read", "555%04d".format(read)) }
        assertEquals(20, ContactRules.tidy(endless, 20) { it }.size)
        assertEquals(20, read)
    }

    @Test
    fun `no log line can carry a person`() {
        val said = "${one("Ana", "5550102")} ${ContactsFound(listOf(one("Ana", "5550102")))}"
        assertFalse(said.contains("Ana") || said.contains("555"))
    }
}
