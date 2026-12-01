package com.relsett.mau

import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Base64
import kotlin.concurrent.thread

/** The request OpenRouter gets, and what is made of its answer, against a server of our own. */
class OpenRouterTest {
    private lateinit var server: ServerSocket
    private var status = 200
    private var reply = ""
    private val requests = mutableListOf<Triple<String, Map<String, String>, String>>()
    private lateinit var take: File

    /** One request per connection: the method, the headers (lowercase), the body. */
    private fun serve() {
        while (!server.isClosed) {
            val s = runCatching { server.accept() }.getOrNull() ?: return
            s.use {
                val input = s.getInputStream().buffered()
                fun line(): String {
                    val b = StringBuilder()
                    while (true) {
                        val c = input.read()
                        if (c < 0 || c == '\n'.code) break
                        if (c != '\r'.code) b.append(c.toChar())
                    }
                    return b.toString()
                }
                val method = line().substringBefore(' ')
                val headers = mutableMapOf<String, String>()
                while (true) {
                    val l = line()
                    if (l.isEmpty()) break
                    headers[l.substringBefore(':').trim().lowercase()] = l.substringAfter(':').trim()
                }
                val body = ByteArray(headers["content-length"]?.toInt() ?: 0)
                var n = 0
                while (n < body.size) n += input.read(body, n, body.size - n).also { if (it < 0) return }
                synchronized(requests) { requests += Triple(method, headers, String(body)) }
                val out = reply.toByteArray()
                s.getOutputStream().write("HTTP/1.1 $status X\r\nContent-Length: ${out.size}\r\nConnection: close\r\n\r\n".toByteArray() + out)
                s.getOutputStream().flush()
            }
        }
    }

    @Before fun setUp() {
        server = ServerSocket(0, 0, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) { serve() }
        take = File.createTempFile("take", ".wav").apply {
            writeBytes(Wav.header(4) + byteArrayOf(1, 2, 3, 4))
            deleteOnExit()
        }
    }

    @After fun tearDown() = server.close()

    private val endpoint get() = "http://127.0.0.1:${server.localPort}/api/v1/chat/completions"

    private fun answer(content: String) = JSONObject().put(
        "choices", org.json.JSONArray().put(JSONObject().put("message", JSONObject().put("role", "assistant").put("content", content))),
    ).toString()

    @Test fun theTakeGoesAsAudioWithThePrompt() = runBlocking {
        reply = answer("  Запусти тесты, please.\n")
        val text = OpenRouter.transcribe(take, " sk-or-key \n", "~google/gemini-flash-latest", endpoint)
        assertEquals("Запусти тесты, please.", text)
        val (method, headers, body) = requests.single()
        assertEquals("POST", method)
        assertEquals("Bearer sk-or-key", headers["authorization"])
        assertEquals("application/json", headers["content-type"])
        assertEquals("Mau", headers["x-title"])
        val json = JSONObject(body)
        assertEquals("~google/gemini-flash-latest", json.getString("model"))
        assertEquals(0, json.getInt("temperature"))
        val messages = json.getJSONArray("messages")
        assertEquals(2, messages.length())
        assertEquals("system", messages.getJSONObject(0).getString("role"))
        assertEquals(OpenRouter.PROMPT, messages.getJSONObject(0).getString("content"))
        val user = messages.getJSONObject(1)
        assertEquals("user", user.getString("role"))
        val part = user.getJSONArray("content").getJSONObject(0)
        assertEquals("input_audio", part.getString("type"))
        assertEquals("wav", part.getJSONObject("input_audio").getString("format"))
        assertArrayEquals(take.readBytes(), Base64.getDecoder().decode(part.getJSONObject("input_audio").getString("data")))
    }

    @Test fun itsErrorInItsWords() = runBlocking {
        status = 401
        reply = """{"error":{"message":"No auth credentials found","code":401}}"""
        try {
            OpenRouter.transcribe(take, "bad", "m", endpoint)
            fail("no error")
        } catch (e: VoiceException) {
            assertEquals(Words.Text("OpenRouter: No auth credentials found"), e.words)
        }
        status = 502
        reply = "<html>Bad gateway</html>"
        try {
            OpenRouter.transcribe(take, "k", "m", endpoint)
            fail("no error")
        } catch (e: VoiceException) {
            assertEquals(Words.Text("OpenRouter: HTTP 502"), e.words)
        }
    }

    @Test fun silenceIsNothing() = runBlocking {
        reply = answer("Thanks for watching!")
        assertEquals("", OpenRouter.transcribe(take, "k", "m", endpoint))
        reply = """{"choices":[]}"""
        assertEquals("", OpenRouter.transcribe(take, "k", "m", endpoint))
        // Nothing said: a JSON null, never the word "null".
        reply = """{"choices":[{"message":{"role":"assistant","content":null}}]}"""
        assertEquals("", OpenRouter.transcribe(take, "k", "m", endpoint))
    }
}
