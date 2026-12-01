package com.relsett.mau

import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class QrDecoderTest {
    private val ticket = "mau1:" + "ab".repeat(32) + "-" + "cd".repeat(16) + "#MacBook-Pro"

    /** A frame's Y plane with the code on it: rows `stride` bytes apart, as cameras pad them. */
    private fun frame(text: String, stride: Int, inverted: Boolean = false): Pair<ByteArray, Int> {
        val m = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 300, 300)
        val luma = ByteArray(stride * m.height)
        for (y in 0 until m.height) for (x in 0 until m.width) {
            val dark = m.get(x, y) != inverted
            luma[y * stride + x] = (if (dark) 10 else 240).toByte()
        }
        return luma to m.width
    }

    @Test fun readsTheCode() {
        val (luma, side) = frame(ticket, 300)
        assertEquals(ticket, QrDecoder().decode(luma, 300, side, side))
    }

    @Test fun rowsWithPadding() {
        val (luma, side) = frame(ticket, 320)
        assertEquals(ticket, QrDecoder().decode(luma, 320, side, side))
    }

    /** As a dark terminal shows it: light on dark. */
    @Test fun lightOnDark() {
        val (luma, side) = frame(ticket, 300, inverted = true)
        assertEquals(ticket, QrDecoder().decode(luma, 300, side, side))
    }

    @Test fun nothingThere() {
        assertNull(QrDecoder().decode(ByteArray(100 * 100) { 120 }, 100, 100, 100))
    }
}
