// What the routes share.
package app

import std.IteratorResult
import std.IteratorYieldResult
import std.Uint8Array
import std.at
import std.length
import std.next
import std.setAt
import std.value
import workers.*

/** A request, whatever its body and `cf` types. */
typealias HttpRequest = Request<*, *>

/**
 * A plain-text response. The init is a dictionary, a JS object built field
 * by field, and its status a `u16` (annotate.d.ts).
 */
fun text(body: String, status: UShort = 200u): Response {
    val init = ResponseInit().apply {
        setStatus(status)
        setHeaders(Headers().apply { set("content-type", "text/plain; charset=utf-8") })
    }
    return Response(body, init)
}

/** A typed array's bytes, which a `buffer` is written as. */
fun Uint8Array.bytes(): ByteArray = ByteArray(length.toInt()) { at(it)!!.toInt().toByte() }

/** The bytes in a fresh JS `Uint8Array`: a typed array's copy is no binding of its own. */
fun ByteArray.toUint8Array(): Uint8Array =
    Uint8Array(size.toDouble()).also { a -> forEachIndexed { i, b -> a.setAt(i.toUInt(), b.toUByte().toDouble()) } }

/** The bytes of a JS `Uint8Array`, in hex. */
fun Uint8Array.hex(): String =
    (0 until length.toInt()).joinToString("") { at(it)!!.toString(16).padStart(2, '0') }

/**
 * A step of a JS iterator of `T`, or null at its end. A `next()` returns a
 * union of its two results, which the bridge tells apart by `done`, and
 * the union erases the type they hold.
 */
fun <T : JsAny?> IteratorResult.yielded(): IteratorYieldResult<T>? =
    (this as? IteratorResult.IteratorYieldResult)?.value?.unsafeCast<IteratorYieldResult<T>>()

/** The values of a JS iterator of `T`: the return result ends the sequence. */
fun <T : JsAny?> std.Iterator<T>.values(): Sequence<T> =
    generateSequence { next().yielded<T>() }.map { it.value }
