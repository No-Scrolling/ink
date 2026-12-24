package com.vandam.ink

import android.net.Network
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.util.Base64
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.Socket
import java.net.URI
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.zip.DataFormatException
import java.util.zip.Deflater
import java.util.zip.Inflater
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLPeerUnverifiedException
import javax.net.ssl.SSLSocket

/** What a [WebSocketClient] tells its owner, from any thread. Nothing follows [closed] or [failed]. */
internal interface WebSocketEvents {
    fun opened(protocol: String)
    fun message(text: String)
    fun message(bytes: ByteArray)
    fun closed(code: Int, reason: String)
    fun failed(cause: Throwable)
}

/** The server answered the request for a WebSocket with [status] instead. */
internal class WebSocketRefused(val status: Int) : IOException("The server responded with HTTP $status")

/** The server broke the protocol or a limit. It is told [code]. */
internal class WebSocketViolation(val code: Int, message: String) : IOException(message)

/** [addresses] in the order to try them: the preferred family first, then in turn, as RFC 8305 has it. */
internal fun alternated(addresses: List<InetAddress>): List<InetAddress> {
    val (first, second) = addresses.partition { it.javaClass == addresses[0].javaClass }
    return (0 until maxOf(first.size, second.size)).flatMap { listOfNotNull(first.getOrNull(it), second.getOrNull(it)) }
}

/** One RFC 6455 connection, with the compression of RFC 7692 when the server offers it. */
internal class WebSocketClient(
    url: String,
    private val headers: List<Pair<String, String>>,
    private val protocols: List<String>,
    private val pingMs: Long,
    private val network: Network?,
    private val events: WebSocketEvents,
    private val resolve: (String) -> Array<InetAddress> = { network?.getAllByName(it) ?: InetAddress.getAllByName(it) },
) {
    private val uri = Uri.parse(url)
    private val secure = uri.scheme.equals("wss", true)
    private val host = requireNotNull(uri.host) { "The WebSocket URL has no host" }
    private val port = if (uri.port >= 0) uri.port else if (secure) 443 else 80
    private val random = SecureRandom()
    /** Writes frames in order, sends pings and gives up on a server which never closes. */
    private val thread = HandlerThread("ink-websocket-writer")
    private lateinit var writer: Handler
    private lateinit var socket: Socket
    private lateinit var input: DataInputStream
    /** Those which try the host's addresses, and then the one which reached it. */
    private var sockets = emptyList<Socket>()
    private var deflater: Deflater? = null
    private var inflater: Inflater? = null
    private var keepsInflater = true
    private var keepsDeflater = true
    private var queued = 0L
    private var open = false
    private var closing = false
    private var finished = false
    @Volatile private var awaitingPong = false

    fun start() = Thread({
        try {
            connect()
            read()
        } catch (error: Exception) { fail(error) }
    }, "ink-websocket").start()

    /** The bytes which [send] has accepted and the socket has not. */
    @Synchronized fun queueSize() = queued

    fun send(text: String) = send(TEXT, text.toByteArray())
    fun send(bytes: ByteArray) = send(BINARY, bytes)

    @Synchronized private fun send(kind: Int, bytes: ByteArray): Boolean {
        if (!open || closing || finished) return false
        queued += bytes.size
        return writer.post { write(kind, bytes); synchronized(this) { queued -= bytes.size } }
    }

    /** Asks the server to close, once everything accepted by [send] has gone. */
    fun close(code: Int, reason: String) {
        synchronized(this) {
            if (closing || finished) return
            closing = true
            if (open) {
                writer.post { write(CLOSE, status(code) + reason.toByteArray()) }
                writer.postDelayed({ fail(IOException("The server did not close the WebSocket")) }, CLOSE_TIMEOUT_MS)
                return
            }
        }
        fail(IOException("The WebSocket was closed before it opened"))
    }

    /** Drops the connection without another word to anyone. */
    fun cancel() { finish(null) }

    private fun fail(error: Exception) {
        if (finish((error as? WebSocketViolation)?.let { status(it.code) })) events.failed(error)
    }

    private fun status(code: Int) = byteArrayOf((code shr 8).toByte(), code.toByte())

    /** Ends the connection, first sending [farewell] in a close frame unless one has gone. False if it had ended. */
    private fun finish(farewell: ByteArray?): Boolean {
        val says: Boolean
        synchronized(this) {
            if (finished) return false
            finished = true
            says = open && farewell != null
            if (says && !closing) writer.post { write(CLOSE, farewell!!) }
        }
        // This drops the pings and the wait for a server which never closes.
        thread.quitSafely()
        if (says) thread.join(FAREWELL_MS)
        sockets.forEach { runCatching(it::close) }
        return true
    }

    private fun connect() {
        val name = host.removeSurrounding("[", "]")
        // Only https: selects the proxy which tunnels.
        val proxy = ProxySelector.getDefault()?.select(URI.create("https://$host:$port"))?.firstOrNull { it.type() == Proxy.Type.HTTP }
            ?.address() as? InetSocketAddress
        val connected = dial(proxy?.hostString ?: name, proxy?.port ?: port)
        connected.soTimeout = HANDSHAKE_TIMEOUT_MS
        if (proxy != null) {
            connected.getOutputStream().write("CONNECT $host:$port HTTP/1.1\r\nHost: $host:$port\r\n\r\n".toByteArray())
            val status = response(connected)["status"]!!.toInt()
            if (status != 200) throw WebSocketRefused(status)
        }
        socket = if (secure) SSLContext.getDefault().socketFactory.createSocket(connected, name, port, true).also {
            (it as SSLSocket).startHandshake()
            if (!HttpsURLConnection.getDefaultHostnameVerifier().verify(name, it.session)) throw SSLPeerUnverifiedException("The certificate is not for $name")
        } else connected
        val protocol = handshake()
        socket.soTimeout = 0
        input = DataInputStream(BufferedInputStream(socket.getInputStream()))
        synchronized(this) {
            if (finished) throw IOException("The WebSocket was closed")
            open = true
            thread.start()
            writer = Handler(thread.looper)
            writer.postDelayed(::ping, pingMs)
        }
        events.opened(protocol)
    }

    private fun ping() {
        if (awaitingPong) return fail(IOException("The server did not answer a ping"))
        awaitingPong = true
        write(PING, byteArrayOf())
        writer.postDelayed(::ping, pingMs)
    }

    /**
     * Connects to whichever of a host's addresses answers first. Each gets a short time alone, so that one which
     * never answers, as on a network with broken IPv6, does not hold up the others.
     */
    private fun dial(name: String, port: Int): Socket {
        val addresses = alternated(resolve(name).toList()).iterator()
        val results = LinkedBlockingQueue<Pair<Socket, Exception?>>()
        var failure: Exception? = null
        var trying = 0
        while (addresses.hasNext() || trying > 0) {
            if (addresses.hasNext()) {
                val address = InetSocketAddress(addresses.next(), port)
                val candidate = network?.socketFactory?.createSocket() ?: Socket()
                synchronized(this) {
                    if (finished) throw IOException("The WebSocket was closed")
                    sockets += candidate
                }
                trying++
                Thread({
                    results.add(candidate to try {
                        candidate.tcpNoDelay = true
                        candidate.connect(address, CONNECT_TIMEOUT_MS)
                        null
                    } catch (error: Exception) { error })
                }, "ink-websocket-dial").start()
            }
            val (candidate, error) = (if (addresses.hasNext()) results.poll(NEXT_ADDRESS_MS, TimeUnit.MILLISECONDS) else results.take()) ?: continue
            trying--
            if (error == null) {
                val others = synchronized(this) {
                    if (finished) throw IOException("The WebSocket was closed")
                    (sockets - candidate).also { sockets = listOf(candidate) }
                }
                others.forEach { runCatching(it::close) }
                return candidate
            }
            candidate.close()
            failure = failure ?: error
        }
        throw failure ?: IOException("$name has no address")
    }

    /** Asks for a WebSocket, and returns the protocol which the server chose. */
    private fun handshake(): String {
        val key = Base64.encodeToString(ByteArray(16).also(random::nextBytes), Base64.NO_WRAP)
        val request = StringBuilder("GET ").append(Uri.encode(uri.encodedPath.orEmpty().ifEmpty { "/" }, ALLOWED))
        uri.encodedQuery?.let { request.append('?').append(Uri.encode(it, "$ALLOWED?")) }
        request.append(" HTTP/1.1\r\nHost: ").append(host)
        if (uri.port >= 0 && port != if (secure) 443 else 80) request.append(':').append(port)
        request.append("\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: permessage-deflate\r\nSec-WebSocket-Key: ")
            .append(key).append("\r\n")
        if (protocols.isNotEmpty()) request.append("Sec-WebSocket-Protocol: ").append(protocols.joinToString(", ")).append("\r\n")
        if (headers.none { it.first.equals("User-Agent", true) }) request.append("User-Agent: ").append(System.getProperty("http.agent")).append("\r\n")
        for ((name, value) in headers) request.append(name).append(": ").append(value).append("\r\n")
        socket.getOutputStream().write(request.append("\r\n").toString().toByteArray())

        val answer = response(socket)
        val status = answer["status"]!!.toInt()
        if (status != 101) throw WebSocketRefused(status)
        val accepted = Base64.encodeToString(MessageDigest.getInstance("SHA-1").digest("${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11".toByteArray()), Base64.NO_WRAP)
        val protocol = answer["sec-websocket-protocol"].orEmpty()
        if (!answer["upgrade"].equals("websocket", true) || answer["connection"]?.split(',')?.any { it.trim().equals("upgrade", true) } != true ||
            answer["sec-websocket-accept"] != accepted || protocol.isNotEmpty() && protocol !in protocols
        ) throw IOException("The server did not accept the WebSocket")
        answer["sec-websocket-extensions"]?.takeIf { it.isNotEmpty() }?.let { extension ->
            val parameters = extension.split(';').map { it.trim().lowercase() }
            // Anything else was not offered. The size of the server's window does not matter: Android's is the largest.
            if (parameters[0] != "permessage-deflate" || parameters.drop(1).any { it !in NO_TAKEOVER && !it.startsWith("server_max_window_bits=") }) {
                throw IOException("The server chose an unknown WebSocket extension")
            }
            keepsInflater = NO_TAKEOVER[0] !in parameters
            keepsDeflater = NO_TAKEOVER[1] !in parameters
            inflater = Inflater(true)
            deflater = Deflater(Deflater.DEFAULT_COMPRESSION, true)
        }
        return protocol
    }

    /** Reads the head of an HTTP response, byte by byte because what follows is not part of it. */
    private fun response(from: Socket): Map<String, String> {
        val stream = from.getInputStream()
        val head = StringBuilder()
        while (!head.endsWith("\r\n\r\n")) {
            val byte = stream.read()
            if (byte < 0) throw EOFException("The server closed the connection")
            if (head.length == MAX_HEAD) throw IOException("The server's response is too long")
            head.append(byte.toChar())
        }
        val lines = head.trimEnd().split("\r\n")
        val status = lines[0].split(' ').getOrNull(1)?.takeIf { lines[0].startsWith("HTTP/1.") && it.toIntOrNull() != null }
            ?: throw IOException("The server's response is not HTTP")
        val values = HashMap<String, String>()
        for (line in lines.drop(1)) {
            val name = line.substringBefore(':').trim().lowercase()
            val value = line.substringAfter(':', "").trim()
            values[name] = values[name]?.let { "$it, $value" } ?: value
        }
        values["status"] = status
        return values
    }

    private fun read() {
        val message = ByteArrayOutputStream()
        var kind = 0
        var compressed = false
        while (true) {
            val first = input.readUnsignedByte()
            val second = input.readUnsignedByte()
            val code = first and 15
            val last = first and 128 != 0
            val length = when (val short = second and 127) {
                126 -> input.readUnsignedShort().toLong()
                127 -> input.readLong()
                else -> short.toLong()
            }
            val starts = code == TEXT || code == BINARY
            val control = code >= CLOSE
            // Only the first frame of a message says that it is compressed.
            val flags = first and if (starts && inflater != null) 0x30 else 0x70
            if (flags != 0 || second and 128 != 0 || (if (control) !last || length > 125 || code > PONG else if (starts) kind != 0 else code != 0 || kind == 0)) {
                throw WebSocketViolation(PROTOCOL_ERROR, "The server broke the WebSocket protocol")
            }
            if (length < 0 || message.size() + length > MAX_MESSAGE) tooLong()
            val bytes = ByteArray(length.toInt())
            input.readFully(bytes)
            when {
                code == PING -> writer.post { write(PONG, bytes) }
                code == PONG -> awaitingPong = false
                code == CLOSE -> return closed(bytes)
                else -> {
                    if (starts) { kind = code; compressed = first and 64 != 0 }
                    message.write(bytes)
                    if (last) {
                        val whole = if (compressed) inflate(message.toByteArray()) else message.toByteArray()
                        message.reset()
                        if (kind == TEXT) events.message(text(whole)) else events.message(whole)
                        kind = 0
                    }
                }
            }
        }
    }

    /** The server closed, or answered a [close]. */
    private fun closed(bytes: ByteArray) {
        val code = if (bytes.size < 2) NO_STATUS else (bytes[0].toInt() and 255 shl 8) or (bytes[1].toInt() and 255)
        // These describe an ending without a close frame, so none can carry them.
        if (bytes.size == 1 || code < 1000 || code >= 5000 || bytes.size > 1 && code in RESERVED) {
            throw WebSocketViolation(PROTOCOL_ERROR, "The server broke the WebSocket protocol")
        }
        val reason = if (bytes.size > 2) text(bytes.copyOfRange(2, bytes.size)) else ""
        if (finish(bytes)) events.closed(code, reason)
    }

    private fun text(bytes: ByteArray) = try { Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString() }
        catch (_: CharacterCodingException) { throw WebSocketViolation(1007, "The server sent text which is not UTF-8") }

    private fun tooLong(): Nothing = throw WebSocketViolation(TOO_LONG, "WebSocket message exceeds 256 KiB")

    private fun inflate(bytes: ByteArray): ByteArray {
        val inflater = inflater!!
        val output = ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        try {
            // Each message leaves out the end of its last block.
            for (part in arrayOf(bytes, DEFLATE_END)) {
                inflater.setInput(part)
                while (!inflater.finished()) {
                    val size = inflater.inflate(buffer)
                    if (size == 0) break
                    output.write(buffer, 0, size)
                    if (output.size() > MAX_MESSAGE) tooLong()
                }
            }
        } catch (_: DataFormatException) { throw WebSocketViolation(1007, "The server sent damaged data") }
        if (!keepsInflater || inflater.finished()) inflater.reset()
        return output.toByteArray()
    }

    private fun deflate(deflater: Deflater, bytes: ByteArray): ByteArray {
        val output = ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        deflater.setInput(bytes)
        do {
            val size = deflater.deflate(buffer, 0, buffer.size, Deflater.SYNC_FLUSH)
            output.write(buffer, 0, size)
        } while (size == buffer.size)
        if (!keepsDeflater) deflater.reset()
        return output.toByteArray().copyOf(output.size() - DEFLATE_END.size)
    }

    private fun write(kind: Int, bytes: ByteArray) {
        try {
            val deflater = deflater?.takeIf { kind < CLOSE && bytes.size >= MIN_DEFLATED }
            val payload = if (deflater != null) deflate(deflater, bytes) else bytes
            val size = payload.size
            val frame = ByteBuffer.allocate(14 + size)
            frame.put((128 or (if (deflater != null) 64 else 0) or kind).toByte())
            when {
                size < 126 -> frame.put((128 or size).toByte())
                size < 65536 -> frame.put((128 or 126).toByte()).putShort(size.toShort())
                else -> frame.put((128 or 127).toByte()).putLong(size.toLong())
            }
            val mask = ByteArray(4).also(random::nextBytes)
            frame.put(mask)
            for (index in payload.indices) frame.put((payload[index].toInt() xor mask[index and 3].toInt()).toByte())
            socket.getOutputStream().write(frame.array(), 0, frame.position())
        } catch (error: IOException) { fail(error) }
    }

    private companion object {
        const val TEXT = 1
        const val BINARY = 2
        const val CLOSE = 8
        const val PING = 9
        const val PONG = 10
        const val PROTOCOL_ERROR = 1002
        const val NO_STATUS = 1005
        const val TOO_LONG = 1009
        val RESERVED = setOf(1004, NO_STATUS, 1006, 1015)
        const val MAX_MESSAGE = 256 * 1024
        const val MAX_HEAD = 64 * 1024
        /** Compressing less than this saves nothing. */
        const val MIN_DEFLATED = 1024
        const val CONNECT_TIMEOUT_MS = 30_000
        /** How long an address is tried before the next one joins it. */
        const val NEXT_ADDRESS_MS = 250L
        const val HANDSHAKE_TIMEOUT_MS = 30_000
        const val CLOSE_TIMEOUT_MS = 60_000L
        const val FAREWELL_MS = 1_000L
        /** What stands as it is in a path. Uri.encode always keeps letters, digits and `_-!.~'()*`. */
        const val ALLOWED = "/%:@$&+,;=[]|"
        val NO_TAKEOVER = arrayOf("server_no_context_takeover", "client_no_context_takeover")
        val DEFLATE_END = byteArrayOf(0, 0, -1, -1)
    }
}
