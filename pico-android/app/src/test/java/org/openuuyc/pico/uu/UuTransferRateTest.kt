package org.openuuyc.pico.uu

import org.junit.Assert.*
import org.junit.Test

class UuTransferRateTest {
    @Test fun recentSpeedAndAverageExcludeResumedBytes() {
        val rate = UuTransferRate()
        assertNull(rate.observe(40_000, 100).recent)
        assertNull(rate.observe(40_200, 400).recent)
        assertEquals(1_000L, rate.observe(41_000, 1100).recent)
        assertEquals(2_000L, rate.observe(44_000, 2100).recent)
        assertEquals(1600L, rate.average(2600))
    }
}
