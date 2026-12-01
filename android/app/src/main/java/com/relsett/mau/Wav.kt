package com.relsett.mau

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Takes as WAV files: 16 kHz, mono, 16-bit, as the iPhone records them, so a take kept for
 * training reads the same on the Mac whichever phone made it.
 */
object Wav {
    const val HEADER = 44
    /** Bytes of one second of a take. */
    const val BYTES_PER_SECOND = Speech.RATE * 2

    /** The 44-byte header of a 16-bit PCM WAV with `dataBytes` of samples. */
    fun header(dataBytes: Int, rate: Int = Speech.RATE, channels: Int = 1): ByteArray {
        val b = ByteBuffer.allocate(HEADER).order(ByteOrder.LITTLE_ENDIAN)
        b.put("RIFF".toByteArray()).putInt(36 + dataBytes).put("WAVE".toByteArray())
        b.put("fmt ".toByteArray()).putInt(16).putShort(1).putShort(channels.toShort())
        b.putInt(rate).putInt(rate * channels * 2).putShort((channels * 2).toShort()).putShort(16)
        b.put("data".toByteArray()).putInt(dataBytes)
        return b.array()
    }

    /** Samples as little-endian 16-bit bytes. */
    fun bytes(samples: ShortArray, count: Int = samples.size): ByteArray {
        val b = ByteBuffer.allocate(count * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (i in 0 until count) b.putShort(samples[i])
        return b.array()
    }

    /** Sets the sizes in the header of a file written with a placeholder one. */
    fun finish(file: RandomAccessFile) {
        val data = (file.length() - HEADER).toInt().coerceAtLeast(0)
        file.seek(0)
        file.write(header(data))
    }

    /**
     * Sets the sizes in the header of a take whose recording was cut short (the app was
     * stopped before it could), from the file's length. A header that is right stays as it is.
     */
    fun repair(file: File) {
        RandomAccessFile(file, "rw").use { f ->
            if (f.length() < HEADER) return
            val head = ByteArray(HEADER)
            f.readFully(head)
            if (String(head, 0, 4) != "RIFF" || String(head, 36, 4) != "data") return
            val said = ByteBuffer.wrap(head).order(ByteOrder.LITTLE_ENDIAN).getInt(40)
            if (said.toLong() != f.length() - HEADER) finish(f)
        }
    }

    /** How long a take is, from its size. */
    fun seconds(file: File): Double = (file.length() - HEADER).coerceAtLeast(0) / BYTES_PER_SECOND.toDouble()

    /**
     * The samples of a 16-bit PCM WAV at 16 kHz as -1…1, channels mixed: what Whisper reads.
     * Chunks other than "fmt " and "data" are skipped.
     */
    fun samples(file: File): FloatArray = samples(file.readBytes())

    fun samples(data: ByteArray): FloatArray {
        val b = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN)
        if (data.size < 12 || String(data, 0, 4) != "RIFF" || String(data, 8, 4) != "WAVE") throw IOException("not a WAV file")
        b.position(12)
        var channels = 0
        var rate = 0
        var bits = 0
        var format = 0
        while (b.remaining() >= 8) {
            val id = String(data, b.position(), 4)
            b.position(b.position() + 4)
            val size = b.int.toLong() and 0xffffffffL
            val start = b.position()
            // A data chunk that says it is empty or runs past the file (a recording cut short) goes to its end.
            val end = if (id == "data" && (size == 0L || start + size > data.size)) data.size else minOf(data.size.toLong(), start + size).toInt()
            when (id) {
                "fmt " -> {
                    format = b.short.toInt()
                    channels = b.short.toInt()
                    rate = b.int
                    b.int
                    b.short
                    bits = b.short.toInt()
                }
                "data" -> {
                    if (format != 1 || bits != 16 || channels < 1) throw IOException("not 16-bit PCM")
                    if (rate != Speech.RATE) throw IOException("not 16 kHz")
                    val frames = (end - start) / (2 * channels)
                    val out = FloatArray(frames)
                    b.position(start)
                    for (i in 0 until frames) {
                        var sum = 0
                        repeat(channels) { sum += b.short }
                        out[i] = sum / (32768f * channels)
                    }
                    return out
                }
            }
            // Chunks are padded to an even size.
            b.position(minOf(data.size, end + (end - start) % 2))
        }
        throw IOException("no samples")
    }
}
