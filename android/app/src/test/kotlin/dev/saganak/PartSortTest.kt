package dev.saganak

import dev.saganak.ui.PartFigures
import dev.saganak.ui.PartSort
import dev.saganak.ui.sortParts
import org.junit.Assert.assertEquals
import org.junit.Test

class PartSortTest {

    private val rows = listOf(
        PartFigures(0, 50, 0.5, 10),
        PartFigures(1, 200, 0.2, null),
        PartFigures(2, 50, null, 30),
    )

    private fun sorted(by: PartSort, reversed: Boolean = false) = sortParts(rows, by, reversed) { it }.map { it.index }

    @Test
    fun figuresStartWithTheLargestAndNumbersWithTheSmallest() {
        assertEquals(listOf(0, 1, 2), sorted(PartSort.NUMBER))
        assertEquals(listOf(2, 1, 0), sorted(PartSort.NUMBER, reversed = true))
        assertEquals(listOf(1, 0, 2), sorted(PartSort.DOWNLOADED))
        assertEquals(listOf(0, 2, 1), sorted(PartSort.DOWNLOADED, reversed = true))
    }

    @Test
    fun aRowWithoutTheFigureComesLastEitherWay() {
        assertEquals(listOf(0, 1, 2), sorted(PartSort.PROGRESS))
        assertEquals(listOf(1, 0, 2), sorted(PartSort.PROGRESS, reversed = true))
        assertEquals(listOf(2, 0, 1), sorted(PartSort.SPEED))
        assertEquals(listOf(0, 2, 1), sorted(PartSort.SPEED, reversed = true))
    }
}
