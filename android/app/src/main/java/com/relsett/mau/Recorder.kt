package com.relsett.mau

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import kotlin.math.log10
import kotlin.math.sqrt

/** Records a take into a WAV file, saying how loud it is every 50 ms. */
interface Recorder {
    /** Starts recording into `file`; `level` (0…1) is called from the recording thread. */
    fun start(file: File, level: (Float) -> Unit)
    /** Stops, and leaves a complete WAV file. */
    fun stop()
}

/** The microphone through AudioRecord: 16 kHz mono 16-bit, the source tuned for speech recognition. */
class MicRecorder : Recorder {
    private var record: AudioRecord? = null
    private var thread: Thread? = null
    @Volatile private var running = false

    @SuppressLint("MissingPermission") // Asked before: Dictation.start.
    override fun start(file: File, level: (Float) -> Unit) {
        val min = AudioRecord.getMinBufferSize(Speech.RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        if (min <= 0) throw IOException("no microphone")
        val r = AudioRecord(
            MediaRecorder.AudioSource.VOICE_RECOGNITION, Speech.RATE,
            AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(min, CHUNK * 2 * 4),
        )
        if (r.state != AudioRecord.STATE_INITIALIZED) {
            r.release()
            throw IOException("the microphone did not start")
        }
        val out = try {
            RandomAccessFile(file, "rw").apply {
                setLength(0)
                write(Wav.header(0))
            }
        } catch (e: IOException) {
            r.release()
            throw e
        }
        val started = runCatching { r.startRecording() }.isSuccess && r.recordingState == AudioRecord.RECORDSTATE_RECORDING
        if (!started) {
            r.release()
            out.close()
            throw IOException("the microphone is busy")
        }
        record = r
        running = true
        thread = Thread({
            val buf = ShortArray(CHUNK)
            try {
                while (running) {
                    val n = r.read(buf, 0, CHUNK)
                    if (n <= 0) {
                        if (n < 0) break
                        continue
                    }
                    out.write(Wav.bytes(buf, n))
                    level(level(buf, n))
                }
            } finally {
                runCatching { Wav.finish(out) }
                out.close()
                // Here, once nothing reads from it any more.
                r.release()
            }
        }, "mau-recorder").apply { start() }
    }

    override fun stop() {
        running = false
        record?.let { runCatching { it.stop() } }
        thread?.join(2_000)
        record = null
        thread = null
    }

    companion object {
        /** 50 ms of samples. */
        const val CHUNK = Speech.RATE / 20

        /** As iOS's meter: the average power in dB, -50…0 as 0…1. */
        fun level(samples: ShortArray, count: Int): Float {
            if (count <= 0) return 0f
            var sum = 0.0
            for (i in 0 until count) sum += samples[i].toDouble() * samples[i]
            val rms = sqrt(sum / count) / 32768.0
            val db = if (rms <= 0) -160.0 else 20 * log10(rms)
            return ((db + 50) / 50).toFloat().coerceIn(0f, 1f)
        }
    }
}
