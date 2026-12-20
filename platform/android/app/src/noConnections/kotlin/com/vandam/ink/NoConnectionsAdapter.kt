package com.vandam.ink

internal fun createConnectionsAdapter(context: android.content.Context, emit: ((String) -> Unit)?): NativeAdapter = object : NativeAdapter {
    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) =
        complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Connections are not packaged. Import @ink/network/connections in the app source.", false))
    override fun executeBytes(requestId: Long, operation: String, payload: String, bytes: ByteArray, complete: NativeResultHandler) =
        execute(requestId, operation, payload, complete)
    override fun cancel(requestId: Long) = Unit
}

internal fun restoreConnections(context: android.content.Context) = Unit
