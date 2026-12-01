package com.relsett.mau

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** Takes as WAV files: written as the recorder writes them, read as Whisper reads them. */
class WavTest {
    private fun tmp(): File = File.createTempFile("take", ".wav").apply { deleteOnExit() }

    @Test fun aTakeAsTheRecorderWritesIt() {
        val f = tmp()
        RandomAccessFile(f, "rw").use { out ->
            out.write(Wav.header(0))
            out.write(Wav.bytes(shortArrayOf(0, 16384, -16384, 32767, -32768)))
            out.write(Wav.bytes(shortArrayOf(1, 2, 3), count = 2))
            Wav.finish(out)
        }
        val b = f.readBytes()
        assertEquals("RIFF", String(b, 0, 4))
        val le = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(36 + 14, le.getInt(4))
        assertEquals(1, le.getShort(22).toInt())
        assertEquals(16_000, le.getInt(24))
        assertEquals(32_000, le.getInt(28))
        assertEquals(14, le.getInt(40))
        assertArrayEquals(floatArrayOf(0f, 0.5f, -0.5f, 32767 / 32768f, -1f, 1 / 32768f, 2 / 32768f), Wav.samples(f), 1e-6f)
        assertEquals(14 / 32_000.0, Wav.seconds(f), 1e-9)
    }

    @Test fun otherChunksAreSkippedAndChannelsMixed() {
        val data = Wav.bytes(shortArrayOf(1000, 3000, -2000, -4000))
        val list = "LIST".toByteArray() + ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(3).array() + byteArrayOf(1, 2, 3, 0)
        val header = Wav.header(data.size, channels = 2)
        // RIFF, WAVE, fmt (12 + 24 bytes), then a LIST chunk of odd size, then data.
        val wav = header.copyOfRange(0, 36) + list + header.copyOfRange(36, 44) + data
        assertArrayEquals(floatArrayOf(2000 / 32768f, -3000 / 32768f), Wav.samples(wav), 1e-6f)
    }

    /** The app stopped mid-recording: the header says nothing is there, the samples are. */
    @Test fun aTakeCutShortReadsToItsEnd() {
        val f = tmp()
        f.writeBytes(Wav.header(0) + Wav.bytes(shortArrayOf(16384, -16384, 0)))
        assertArrayEquals(floatArrayOf(0.5f, -0.5f, 0f), Wav.samples(f), 1e-6f)
        Wav.repair(f)
        val le = ByteBuffer.wrap(f.readBytes()).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(6, le.getInt(40))
        assertEquals(42, le.getInt(4))
        assertArrayEquals(floatArrayOf(0.5f, -0.5f, 0f), Wav.samples(f), 1e-6f)
        // One that is right stays as it is.
        val before = f.readBytes()
        Wav.repair(f)
        assertArrayEquals(before, f.readBytes())
    }

    @Test fun onlySixteenKilohertzSixteenBit() {
        val h = Wav.header(4, rate = 44_100) + ByteArray(4)
        assertThrows(IOException::class.java) { Wav.samples(h) }
        assertThrows(IOException::class.java) { Wav.samples("not a wav file at all".toByteArray()) }
        assertThrows(IOException::class.java) { Wav.samples(Wav.header(0).copyOfRange(0, 36)) }
    }

    @Test fun theMeterAsOnIos() {
        assertEquals(0f, MicRecorder.level(ShortArray(800), 800))
        assertEquals(1f, MicRecorder.level(ShortArray(800) { 32767 }, 800), 1e-3f)
        // -20 dB: 0.6 of the bar.
        assertEquals(0.6f, MicRecorder.level(ShortArray(800) { 3277 }, 800), 1e-2f)
        assertEquals(0f, MicRecorder.level(ShortArray(0), 0))
    }
}
