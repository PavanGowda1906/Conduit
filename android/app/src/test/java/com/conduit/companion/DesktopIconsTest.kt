package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DesktopIconsTest {
    private fun at(column: Int, row: Int) = DesktopCell(column, row)

    /** The same cases as in the Linux app (`icons_find_their_cells`). */
    @Test
    fun iconsFindTheirCells() {
        val icons = listOf(DesktopIcon("a.a"), DesktopIcon("b.b"), DesktopIcon("c.c", at(0, 0)), DesktopIcon("d.d"))
        val shown = DesktopIcons.cells(icons, 2, 2)
        assertEquals(listOf(at(0, 1), at(1, 0), at(0, 0), at(1, 1)), shown)
        assertEquals(listOf(at(0, 1), null, at(0, 0), null), DesktopIcons.cells(icons, 1, 2))
        // Dropped on another one: they change places.
        val next = DesktopIcons.drop(icons, shown, 0, at(1, 0))
        assertEquals(listOf(at(1, 0), at(0, 1), at(0, 0), at(1, 1)), DesktopIcons.cells(next, 2, 2))
        val sorted = DesktopIcons.arranged(next) { if (it == "d.d") "A" else it }
        assertEquals(listOf("d.d", "a.a", "b.b", "c.c"), sorted.map { it.packageName })
        assertTrue(sorted.all { it.cell == null })
    }

    @Test
    fun anIconWithoutRoomKeepsItsPlaceForALargerDesktop() {
        val icons = listOf(DesktopIcon("a.a"), DesktopIcon("b.b", at(7, 3)))
        val shown = DesktopIcons.cells(icons, 1, 1)
        assertEquals(listOf(at(0, 0), null), shown)
        assertEquals(at(7, 3), DesktopIcons.drop(icons, shown, 0, at(0, 0))[1].cell)
        assertEquals(listOf<DesktopCell?>(null, null), DesktopIcons.cells(icons, 0, 0))
    }

    @Test
    fun eachAppIsThereOnceAndOnlyRealNames() {
        assertEquals(listOf("a.a", "b.b"), DesktopIcons.of(listOf("a.a", "nope", "b.b", "a.a", "x;y.z")).map { it.packageName })
        assertEquals(DesktopIcons.MAX, DesktopIcons.of((0..200).map { "a.b$it" }).size)
        val icons = DesktopIcons.of(listOf("a.a"))
        assertEquals(icons, DesktopIcons.add(icons, "a.a"))
        assertEquals(icons, DesktopIcons.add(icons, "../x"))
        assertEquals(listOf("a.a", "c.c"), DesktopIcons.add(icons, "c.c").map { it.packageName })
        assertEquals(emptyList<DesktopIcon>(), DesktopIcons.remove(icons, "a.a"))
        val full = DesktopIcons.of((0..200).map { "a.b$it" })
        assertEquals(full, DesktopIcons.add(full, "c.c"))
    }

    @Test
    fun theyAreKeptAsText() {
        val icons = listOf(DesktopIcon("a.a", at(2, 0)), DesktopIcon("b.b"))
        assertEquals("a.a@2.0,b.b", DesktopIcons.encode(icons))
        assertEquals(icons, DesktopIcons.decode("a.a@2.0,b.b"))
        assertEquals(emptyList<DesktopIcon>(), DesktopIcons.decode(""))
        assertEquals(
            listOf(DesktopIcon("a.a"), DesktopIcon("b.b"), DesktopIcon("c.c")),
            DesktopIcons.decode("a.a@-1.0,b.b@9999.0,c.c@1,rubbish,a.a@1.1"),
        )
    }

    @Test
    fun requestsOfTheComputer() {
        fun parse(what: String?, display: Int? = null, packages: String? = null, windows: String? = null) =
            DesktopIconsRequest.parse(what, display, packages, windows)
        assertEquals(DesktopIconsRequest.Show(9), parse("show", display = 9))
        assertNull("the phone's own screen", parse("show", display = 0))
        assertNull(parse("show"))
        assertEquals(DesktopIconsRequest.Hide, parse("hide"))
        assertEquals(DesktopIconsRequest.Replace(listOf("a.a", "b.b")), parse("replace", packages = "a.a,b.b,;rm"))
        assertEquals(DesktopIconsRequest.Replace(emptyList()), parse("replace", packages = ""))
        assertEquals(DesktopIconsRequest.Add("a.a"), parse("add", packages = "a.a"))
        assertNull(parse("add", packages = "a.a,b.b"))
        assertEquals(DesktopIconsRequest.Remove("a.a"), parse("remove", packages = "a.a"))
        assertNull(parse("format"))
        assertNull(parse(null))
        assertEquals(
            DesktopIconsRequest.Windows(mapOf("a.a" to DesktopWindowBounds.Box(-5, 0, 100, 200))),
            parse("windows", windows = "a.a:-5:0:100:200,a.a:1:1:2:2,b.b:9:0:3:4,c.c:1:2:3,d.d:0:0:99999:5"),
        )
        assertEquals(DesktopIconsRequest.Windows(emptyMap()), parse("windows", windows = ""))
    }

    @Test
    fun theAnswerNamesTheIcons() {
        assertEquals("icons:?", DesktopIconsRequest.answer(null))
        assertEquals("icons:", DesktopIconsRequest.answer(emptyList()))
        assertEquals("icons:a.a,b.b", DesktopIconsRequest.answer(listOf(DesktopIcon("a.a", at(1, 1)), DesktopIcon("b.b"))))
    }

    @Test
    fun cellsOnTheDesktop() {
        val grid = DesktopGrid(width = 325, height = 250, left = 14, top = 40, cell = 100)
        assertEquals(3 to 2, grid.columns to grid.rows)
        assertEquals(214 to 140, grid.x(at(2, 1)) to grid.y(at(2, 1)))
        assertEquals(at(2, 1), grid.at(214f, 239f))
        assertNull(grid.at(13f, 50f))
        assertNull(grid.at(50f, 39.5f))
        assertNull(grid.at(314f, 50f))
        assertNull(grid.at(50f, 240f))
        assertEquals(0, DesktopGrid(10, 10, 14, 40, 100).columns)
    }
}
