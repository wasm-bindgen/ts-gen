// What the routes share.
package app

import std.IteratorYieldResult
import std.IteratorYieldResultOrIteratorReturnResult
import std.Uint8Array
import std.at
import std.done
import std.length
import std.next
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

/** The bytes of a JS `Uint8Array`, in hex. */
fun Uint8Array.hex(): String =
    (0 until length.toInt()).joinToString("") { at(it)!!.toString(16).padStart(2, '0') }

/**
 * The values of a JS iterator of `T`. Its `next()` returns a union of its
 * two results, objects the bridge can't tell apart, so each step is read
 * as the yield result.
 */
fun <T : JsAny?> std.Iterator<T>.values(): Sequence<T> =
    generateSequence {
        val step = next() as IteratorYieldResultOrIteratorReturnResult.IteratorYieldResult
        step.value.unsafeCast<IteratorYieldResult<T>>().takeUnless { it.done == true }
    }.map { it.value }
