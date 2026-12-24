package com.vandam.ink

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.math.BigInteger
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketTimeoutException
import java.net.URI
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.zip.Deflater
import java.util.zip.DeflaterOutputStream
import java.util.zip.Inflater
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLException
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.TrustManagerFactory
import javax.security.auth.x500.X500Principal

/** The WebSocket client against a server which this file writes byte by byte. */
internal class WebSocketContracts {
    fun run(test: (String, () -> Unit) -> Unit) {
        test("a WebSocket asks for its page, protocols and headers", ::asks)
        test("messages arrive whole from the frames of RFC 6455", ::receives)
        test("compressed messages arrive whole from the frames of RFC 7692", ::inflates)
        test("sent messages are masked, whole and in order", ::sends)
        test("either side can close a WebSocket", ::closes)
        test("a server which breaks the WebSocket protocol is told why", ::violations)
        test("a response which is not a WebSocket fails", ::refusals)
        test("a server which stops answering pings is dropped", ::pings)
        test("a WebSocket goes through the phone's proxy", ::proxies)
        test("a host's addresses are tried by family in turn", ::families)
        test("a WebSocket reaches whichever address answers and leaves the others", ::races)
        test("a secure WebSocket checks whose certificate it is given", ::certificates)
    }

    private class Events : WebSocketEvents {
        val seen = LinkedBlockingQueue<Any>()
        override fun opened(protocol: String) { seen.add("open $protocol") }
        override fun message(text: String) { seen.add(text) }
        override fun message(bytes: ByteArray) { seen.add(bytes.toList()) }
        override fun closed(code: Int, reason: String) { seen.add("closed $code $reason") }
        override fun failed(cause: Throwable) { seen.add(cause) }
        fun next(): Any = checkNotNull(seen.poll(10, TimeUnit.SECONDS)) { "Nothing happened within 10 seconds" }
        fun expect(expected: Any) { val actual = next(); check(actual == expected) { "Expected $expected, got $actual" } }
        inline fun <reified T : Throwable> failure(): T = next().let { it as? T ?: error("Expected ${T::class.java.simpleName}, got $it") }
        fun nothing() { check(seen.poll(200, TimeUnit.MILLISECONDS) == null) { "Something followed the end" } }
    }

    /** The server's side of one connection. */
    private class Peer(val socket: Socket) {
        val input = DataInputStream(socket.getInputStream())
        val request = generateSequence { line().ifEmpty { null } }.toList()
        fun header(name: String) = request.drop(1).firstOrNull { it.substringBefore(':').equals(name, true) }?.substringAfter(':')?.trim()
        private fun line(): String {
            val text = StringBuilder()
            while (!text.endsWith("\r\n")) text.append(input.readUnsignedByte().toChar())
            return text.dropLast(2).toString()
        }
        fun say(text: String) = socket.getOutputStream().write(text.toByteArray())
        fun accept(extra: String = "") {
            val digest = MessageDigest.getInstance("SHA-1").digest((header("Sec-WebSocket-Key") + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").toByteArray())
            say("HTTP/1.1 101 Switching Protocols\r\nupgrade: WebSocket\r\nCONNECTION: keep-alive, Upgrade\r\nSec-WebSocket-Accept: ${Base64.encodeToString(digest, Base64.NO_WRAP)}\r\n$extra\r\n")
        }
        fun send(vararg bytes: Int) = socket.getOutputStream().write(bytes(*bytes))
        /** The first byte and the unmasked payload of the client's next frame. */
        fun frame(): Pair<Int, ByteArray> {
            val first = input.readUnsignedByte()
            val second = input.readUnsignedByte()
            check(second and 128 != 0) { "The client sent a frame without a mask" }
            val length = when (val short = second and 127) { 126 -> input.readUnsignedShort(); 127 -> input.readLong().toInt(); else -> short }
            val mask = ByteArray(4).also(input::readFully)
            val payload = ByteArray(length).also(input::readFully)
            return first to ByteArray(length) { (payload[it].toInt() xor mask[it % 4].toInt()).toByte() }
        }
        fun ended() = try { input.read() < 0 } catch (_: Exception) { true }
    }

    private fun session(url: String = "ws://localhost:PORT/", headers: List<Pair<String, String>> = emptyList(), protocols: List<String> = emptyList(),
        pingMs: Long = 60_000, tls: SSLContext? = null, proxy: Boolean = false, serve: (Peer) -> Unit, use: (WebSocketClient, Events) -> Unit) {
        val address = InetAddress.getByName("127.0.0.1")
        val listener = tls?.serverSocketFactory?.createServerSocket(0, 2, address) ?: ServerSocket(0, 2, address)
        val problems = LinkedBlockingQueue<Throwable>()
        val server = Thread {
            try {
                listener.accept().use { socket ->
                    socket.soTimeout = 10_000
                    val peer = try { Peer(socket) } catch (_: IOException) { return@use }
                    serve(peer)
                }
            } catch (error: Throwable) { problems.add(error) }
        }
        val events = Events()
        val client = WebSocketClient(url.replace("PORT", listener.localPort.toString()), headers, protocols, pingMs, null, events)
        val proxies = ProxySelector.getDefault()
        try {
            if (proxy) ProxySelector.setDefault(object : ProxySelector() {
                override fun select(uri: URI) = listOf(Proxy(Proxy.Type.HTTP, listener.localSocketAddress))
                override fun connectFailed(uri: URI, address: SocketAddress, error: IOException) = Unit
            })
            server.start()
            client.start()
            use(client, events)
            server.join(10_000)
            problems.poll()?.let { throw it }
        } finally {
            ProxySelector.setDefault(proxies)
            client.cancel()
            listener.close()
        }
    }

    /** A session whose client hangs up before it says anything. */
    private fun distrusts(url: String, tls: SSLContext, use: (Events) -> Unit) = session(url, tls = tls, serve = { error("The client said ${it.request}") }) { _, events ->
        use(events)
        events.nothing()
    }

    private fun asks() = session("ws://localhost:PORT/a b/%C3%A9?q=“1”&r=/?", listOf("X-Ink" to "fixture", "User-Agent" to "ink-test"), listOf("chat.v2", "chat"), serve = { peer ->
        check(peer.request[0] == "GET /a%20b/%C3%A9?q=%E2%80%9C1%E2%80%9D&r=/? HTTP/1.1") { peer.request[0] }
        check(peer.header("Host") == "localhost:${peer.socket.localPort}")
        check(peer.header("Upgrade") == "websocket" && peer.header("Connection") == "Upgrade" && peer.header("Sec-WebSocket-Version") == "13")
        check(Base64.decode(peer.header("Sec-WebSocket-Key"), Base64.DEFAULT).size == 16)
        check(peer.header("Sec-WebSocket-Protocol") == "chat.v2, chat" && peer.header("X-Ink") == "fixture")
        check(peer.request.count { it.startsWith("User-Agent", true) } == 1 && peer.header("User-Agent") == "ink-test")
        peer.accept("Sec-WebSocket-Protocol: chat\r\n")
        peer.frame()
    }) { client, events -> events.expect("open chat"); client.close(1000, "") }

    private fun receives() = session(serve = { peer ->
        peer.accept()
        peer.send(0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f)
        // "Hel", a ping, then "lo".
        peer.send(0x01, 0x03, 0x48, 0x65, 0x6c)
        peer.send(0x89, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f)
        peer.send(0x80, 0x02, 0x6c, 0x6f)
        // A character split between two frames.
        peer.send(0x01, 0x01, 0xc3, 0x80, 0x01, 0xa9)
        peer.send(0x82, 0x7e, 0x01, 0x00, *IntArray(256) { it })
        peer.send(0x82, 0x7f, 0, 0, 0, 0, 0, 1, 0, 0, *IntArray(65536) { it / 256 })
        peer.send(0x82, 0x00)
        val (first, payload) = peer.frame()
        check(first == 0x8a && payload.contentEquals("Hello".toByteArray())) { "The ping was not answered" }
        peer.send(0x88, 0x00)
        peer.frame()
    }) { _, events ->
        events.expect("open ")
        events.expect("Hello")
        events.expect("Hello")
        events.expect("é")
        events.expect(List(256) { it.toByte() })
        events.expect(List(65536) { (it / 256).toByte() })
        events.expect(emptyList<Byte>())
        events.expect("closed 1005 ")
        events.nothing()
    }

    private fun inflates() {
        session(serve = { peer ->
            check(peer.header("Sec-WebSocket-Extensions") == "permessage-deflate")
            peer.accept("Sec-WebSocket-Extensions: permessage-deflate; server_max_window_bits=10\r\n")
            peer.send(0xc1, 0x07, 0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00)
            // The same again, as a reference to the last message.
            peer.send(0xc1, 0x05, 0xf2, 0x00, 0x11, 0x00, 0x00)
            peer.send(0x41, 0x03, 0xf2, 0x48, 0xcd, 0x80, 0x04, 0xc9, 0xc9, 0x07, 0x00)
            // A block without compression, two blocks, and a message without compression.
            peer.send(0xc1, 0x0b, 0x00, 0x05, 0x00, 0xfa, 0xff, 0x48, 0x65, 0x6c, 0x6c, 0x6f, 0x00)
            peer.send(0xc1, 0x0d, 0xf2, 0x48, 0x05, 0x00, 0x00, 0x00, 0xff, 0xff, 0xca, 0xc9, 0xc9, 0x07, 0x00)
            peer.send(0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f)
            // A last block which says it is the last.
            peer.send(0xc1, 0x08, 0xf3, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x00)
            peer.send(0xc1, 0x07, 0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00)
            peer.send(0x88, 0x02, 0x03, 0xe8)
            peer.frame()
        }) { _, events ->
            events.expect("open ")
            repeat(8) { events.expect("Hello") }
            events.expect("closed 1000 ")
        }
        // A server which starts every message afresh.
        session(serve = { peer ->
            peer.accept("Sec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover\r\n")
            repeat(2) { peer.send(0xc1, 0x07, 0xf2, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00) }
            repeat(2) {
                val (first, payload) = peer.frame()
                check(first == 0xc1 && inflate(Inflater(true), payload) == "x".repeat(2000)) { "A message refers to another" }
            }
            peer.send(0x88, 0x00)
        }) { client, events ->
            events.expect("open ")
            repeat(2) { client.send("x".repeat(2000)) }
            repeat(2) { events.expect("Hello") }
            events.expect("closed 1005 ")
        }
    }

    private fun sends() {
        val sizes = listOf(0, 125, 126, 1023, 1024, 65535, 65536, 200_000)
        for (compressed in listOf(false, true)) session(serve = { peer ->
            peer.accept(if (compressed) "Sec-WebSocket-Extensions: permessage-deflate\r\n" else "")
            val inflater = Inflater(true)
            for (size in sizes) {
                val (first, payload) = peer.frame()
                val deflated = compressed && size >= 1024
                check(first == if (deflated) 0xc2 else 0x82) { "$size bytes start with $first" }
                val bytes = if (deflated) inflate(inflater, payload) else String(payload, Charsets.ISO_8859_1)
                check(bytes == body(size)) { "$size bytes changed" }
            }
            val (first, payload) = peer.frame()
            check(first == 0x81 && String(payload) == "“done”")
            val (last, reason) = peer.frame()
            check(last == 0x88 && reason.contentEquals(byteArrayOf(0x0f, 0xa1.toByte()) + "fin".toByteArray())) { "The close frame changed" }
            peer.send(0x88, 0x05, 0x0f, 0xa1, 0x66, 0x69, 0x6e)
        }) { client, events ->
            check(!client.send("too soon"))
            events.expect("open ")
            for (size in sizes) check(client.send(body(size).toByteArray(Charsets.ISO_8859_1)))
            check(client.send("“done”"))
            client.close(4001, "fin")
            check(!client.send("too late"))
            events.expect("closed 4001 fin")
            check(client.queueSize() == 0L)
        }
    }

    private fun closes() {
        session(serve = { peer ->
            peer.accept()
            // It may have more to say before it answers.
            val (first, payload) = peer.frame()
            check(first == 0x88 && payload.contentEquals(byteArrayOf(3, 0xe8.toByte())))
            peer.send(0x81, 0x01, 0x21, 0x88, 0x02, 0x03, 0xe8)
            check(peer.ended())
        }) { client, events -> events.expect("open "); client.close(1000, ""); events.expect("!"); events.expect("closed 1000 "); events.nothing() }
        session(serve = { peer ->
            peer.accept()
            peer.send(0x88, 0x05, 0x03, 0xe9, 0x62, 0x79, 0x65)
            val (first, payload) = peer.frame()
            check(first == 0x88 && payload.contentEquals(byteArrayOf(3, 0xe9.toByte()) + "bye".toByteArray()))
            check(peer.ended())
        }) { _, events -> events.expect("open "); events.expect("closed 1001 bye"); events.nothing() }
        // A lost connection is a failure, and one dropped by its owner says nothing.
        session(serve = { it.accept() }) { _, events -> events.expect("open "); events.failure<EOFException>(); events.nothing() }
        session(serve = { it.accept(); check(it.ended()) }) { client, events -> events.expect("open "); client.cancel(); events.nothing() }
        val asked = CountDownLatch(1)
        session(serve = { asked.countDown(); check(it.ended()) }) { client, events -> asked.await(); client.close(1000, ""); events.failure<IOException>(); events.nothing() }
    }

    private fun violations() {
        val broken = listOf(
            "a mask" to (1002 to intArrayOf(0x81, 0x81, 0, 0, 0, 0, 0x21)),
            "a compressed frame" to (1002 to intArrayOf(0xc1, 0x01, 0x21)),
            "an unknown kind" to (1002 to intArrayOf(0x83, 0x00)),
            "an unknown control frame" to (1002 to intArrayOf(0x8b, 0x00)),
            "a split ping" to (1002 to intArrayOf(0x09, 0x00)),
            "a long ping" to (1002 to intArrayOf(0x89, 0x7e, 0x00, 0x7e, *IntArray(126))),
            "a continuation of nothing" to (1002 to intArrayOf(0x80, 0x00)),
            "a message within a message" to (1002 to intArrayOf(0x01, 0x00, 0x81, 0x00)),
            "a close with one byte" to (1002 to intArrayOf(0x88, 0x01, 0x03)),
            "a close which cannot be sent" to (1002 to intArrayOf(0x88, 0x02, 0x03, 0xee)),
            "text which is not UTF-8" to (1007 to intArrayOf(0x81, 0x02, 0xc3, 0x28)),
            "a message which is too long" to (1009 to intArrayOf(0x82, 0x7f, 0, 0, 0, 0, 0, 4, 0, 1)),
            "a length which no phone has" to (1009 to intArrayOf(0x82, 0x7f, 0xff, 0, 0, 0, 0, 0, 0, 0)),
        )
        for ((name, expected) in broken) session(serve = { peer ->
            peer.accept()
            peer.send(*expected.second)
            told(peer, name, expected.first)
        }) { _, events -> events.expect("open "); check(events.failure<WebSocketViolation>().code == expected.first) { name }; events.nothing() }
        // 300 KB of zeros in 312 bytes, and bytes which are not deflated.
        val bomb = ByteArrayOutputStream().also { out ->
            DeflaterOutputStream(out, Deflater(9, true)).use { it.write(ByteArray(300_000)) }
        }.toByteArray().map { it.toInt() and 255 }
        for ((name, code, payload) in listOf(Triple("a small message which grows", 1009, bomb), Triple("damaged data", 1007, listOf(0xff, 0xff, 0xff)))) session(serve = { peer ->
            peer.accept("Sec-WebSocket-Extensions: permessage-deflate\r\n")
            peer.send(0xc2, 0x7e, payload.size shr 8, payload.size and 255, *payload.toIntArray())
            told(peer, name, code)
        }) { _, events -> events.expect("open "); check(events.failure<WebSocketViolation>().code == code) { name } }
    }

    private fun told(peer: Peer, name: String, code: Int) {
        val (first, payload) = peer.frame()
        check(first == 0x88 && BigInteger(payload).toInt() == code) { "For $name the server heard ${payload.toList()}" }
    }

    private fun refusals() {
        session(serve = { it.say("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n") }) { _, events ->
            check(events.failure<WebSocketRefused>().status == 403)
            events.nothing()
        }
        for ((name, answer) in listOf<Pair<String, (Peer) -> Unit>>(
            "no key" to { it.say("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n") },
            "another key" to { it.say("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n") },
            "a protocol nobody asked for" to { it.accept("Sec-WebSocket-Protocol: chat\r\n") },
            "an extension nobody asked for" to { it.accept("Sec-WebSocket-Extensions: mux\r\n") },
            "a window nobody offered" to { it.accept("Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits=9\r\n") },
            "another protocol" to { it.say("SSH-2.0-OpenSSH_9.9\r\n\r\n") },
        )) session(serve = answer) { _, events -> val cause = events.next(); check(cause is IOException) { "$name: $cause" } }
    }

    private fun pings() = session(pingMs = 300, serve = { peer ->
        peer.accept()
        check(peer.frame().first == 0x89)
        peer.send(0x8a, 0x00)
        check(peer.frame().first == 0x89)
        check(peer.ended())
    }) { _, events -> events.expect("open "); events.failure<Exception>(); events.nothing() }

    private fun proxies() = session("ws://chat.example.com/", proxy = true, serve = { peer ->
        check(peer.request[0] == "CONNECT chat.example.com:80 HTTP/1.1") { peer.request[0] }
        peer.say("HTTP/1.1 200 Connection established\r\n\r\n")
        val tunnel = Peer(peer.socket)
        check(tunnel.request[0] == "GET / HTTP/1.1" && tunnel.header("Host") == "chat.example.com")
        tunnel.accept()
        tunnel.send(0x81, 0x01, 0x21)
        tunnel.frame()
    }) { client, events -> events.expect("open "); events.expect("!"); client.close(1000, "") }

    /** The order of RFC 8305, section 4, for the addresses which a phone prefers in this order. */
    private fun families() {
        fun order(vararg addresses: String) = alternated(addresses.map(InetAddress::getByName)).map { it.hostAddress }
        check(order("2001:db8::1", "2001:db8::2", "2001:db8::3", "192.0.2.1", "192.0.2.2") ==
            listOf("2001:db8::1", "192.0.2.1", "2001:db8::2", "192.0.2.2", "2001:db8::3"))
        check(order("192.0.2.1", "192.0.2.2", "2001:db8::1") == listOf("192.0.2.1", "2001:db8::1", "192.0.2.2"))
        check(order("192.0.2.1") == listOf("192.0.2.1") && order().isEmpty())
    }

    /** An address which never answers: its queue of connections is full, so Linux drops any other. */
    private class Silent(address: InetAddress, port: Int) : AutoCloseable {
        private val listener = ServerSocket(port, 1, address)
        private val waiting = generateSequence {
            Socket().takeIf { runCatching { it.connect(listener.localSocketAddress, 500) }.isSuccess }
        }.take(20).toList().also { check(it.size < 20) { "The queue never filled" } }
        val port get() = listener.localPort
        /** Lets in those who wait, and tells whether there was anyone else within [time] milliseconds. */
        fun reached(time: Int): Boolean {
            repeat(waiting.size) { listener.accept().close() }
            listener.soTimeout = time
            return try { listener.accept().close(); true } catch (_: SocketTimeoutException) { false }
        }
        override fun close() { waiting.forEach(Socket::close); listener.close() }
    }

    private fun dialling() = Thread.getAllStackTraces().keys.count { it.name == "ink-websocket-dial" }

    private fun races() {
        val broken = InetAddress.getByName("::1")
        val good = InetAddress.getByName("127.0.0.1")
        fun client(port: Int, events: Events, vararg addresses: InetAddress) =
            WebSocketClient("ws://chat.example.com:$port/", emptyList(), emptyList(), 60_000, null, events) { arrayOf(*addresses) }
        Silent(broken, 0).use { silent ->
            ServerSocket().use { listener ->
                listener.bind(InetSocketAddress(good, silent.port))
                listener.soTimeout = 5_000
                val events = Events()
                val client = client(silent.port, events, broken, good)
                val started = System.nanoTime()
                client.start()
                listener.accept().use { socket ->
                    val waited = (System.nanoTime() - started) / 1_000_000
                    check(waited in 200..2_000) { "The second address was tried after $waited ms" }
                    val peer = Peer(socket)
                    check(peer.header("Host") == "chat.example.com:${silent.port}")
                    peer.accept()
                    events.expect("open ")
                    peer.send(0x81, 0x01, 0x21)
                    events.expect("!")
                    // The attempt on the other would get through by now, had it not been given up.
                    check(!silent.reached(4_000)) { "The other address was still being tried" }
                    check(dialling() == 0) { "${dialling()} threads still dial" }
                    client.cancel()
                    events.nothing()
                }
            }
        }
        // One which refuses gives way at once, and the first reason is kept when none is left.
        val events = Events()
        val unused = ServerSocket(0, 1, good).use { it.localPort }
        val started = System.nanoTime()
        client(unused, events, broken, good).start()
        check(events.failure<IOException>().message!!.contains("::1")) { "Another failure was reported" }
        check(System.nanoTime() - started < 200_000_000) { "Refusals were waited for" }
        events.nothing()
        Silent(broken, 0).use { first ->
            Silent(good, first.port).use {
                val held = Events()
                val client = client(first.port, held, broken, good)
                client.start()
                val deadline = System.nanoTime() + 5_000_000_000
                while (dialling() < 2) check(System.nanoTime() < deadline) { "Both addresses were never tried" }
                client.cancel()
                while (dialling() > 0) check(System.nanoTime() < deadline) { "A cancelled client still dials" }
                held.nothing()
                check(!first.reached(4_000)) { "A cancelled client connected" }
            }
        }
    }

    private fun certificates() {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val verifier = HttpsURLConnection.getDefaultHostnameVerifier()
        val context = SSLContext.getDefault()
        try {
            KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore").run {
                initialize(KeyGenParameterSpec.Builder("ink-websocket", KeyProperties.PURPOSE_SIGN)
                    .setDigests(KeyProperties.DIGEST_NONE, KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_SHA384, KeyProperties.DIGEST_SHA512)
                    .setCertificateSubject(X500Principal("CN=localhost")).build())
                generateKeyPair()
            }
            val tls = SSLContext.getInstance("TLS").apply {
                init(KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply { init(store, null) }.keyManagers, null, null)
            }
            val url = "wss://localhost:PORT/"
            distrusts(url, tls) { it.failure<SSLException>() }
            // A phone which trusts the certificate, but it names no host.
            SSLContext.setDefault(SSLContext.getInstance("TLS").apply {
                val trusted = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null); setCertificateEntry("ink", store.getCertificate("ink-websocket")) }
                init(null, TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply { init(trusted) }.trustManagers, null)
            })
            distrusts(url, tls) { it.failure<SSLPeerUnverifiedException>() }
            HttpsURLConnection.setDefaultHostnameVerifier { name, _ -> name == "localhost" }
            session(url, tls = tls, serve = { peer -> peer.accept(); check(peer.frame().second.contentEquals("secret".toByteArray())); peer.send(0x81, 0x01, 0x21, 0x88, 0x00) }) { client, events ->
                events.expect("open "); client.send("secret"); events.expect("!"); events.expect("closed 1005 ")
            }
        } finally {
            HttpsURLConnection.setDefaultHostnameVerifier(verifier)
            SSLContext.setDefault(context)
            store.deleteEntry("ink-websocket")
        }
    }

    private companion object {
        fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }
        fun body(size: Int) = String(CharArray(size) { 'a' + it % 251 % 23 })
        fun inflate(inflater: Inflater, payload: ByteArray): String {
            inflater.setInput(payload + bytes(0, 0, 0xff, 0xff))
            val output = ByteArrayOutputStream()
            val buffer = ByteArray(4096)
            while (true) { val size = inflater.inflate(buffer); if (size == 0) break; output.write(buffer, 0, size) }
            return output.toString("ISO-8859-1")
        }
    }
}
