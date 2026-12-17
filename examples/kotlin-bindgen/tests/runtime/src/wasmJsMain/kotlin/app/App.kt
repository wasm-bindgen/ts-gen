// The probe's exports, called from JS through the bridge by test.mjs.
package app

import probe.Err
import probe.Digits
import probe.ErrException
import probe.WebAssembly_ExportValue
import probe.WebAssembly_ImportValue
import probe.Listener
import probe.Mode
import probe.ProbeError
import probe.ProbeErrorException
import probe.Reply
import probe.TailEventHandlerType
import probe.first
import probe.setAt
import probe.toCounter
import probe.toFnUIntToUInt
import probe.toJs
import probe.toMode
import tsgen.runtime.awaitCallback
import tsgen.runtime.delay

/** A tuple result: slot 1 is pushed through tw:ret. */
fun probe_split(n: UInt): Pair<UInt, Boolean> = Pair(n / 2u, n % 2u == 1u)

/** Throws `Busy` for 0, and a foreign exception for 1: both reach JS through set:ProbeError. */
fun probe_check(n: UInt): UInt = when (n) {
    0u -> throw ProbeErrorException(ProbeError.Busy("busy".toJsString()))
    1u -> throw IllegalStateException("one")
    else -> n * 10u
}

/** Whether a `Str?` box is none: either empty. */
fun probe_absent(v: JsString?): Boolean = v == null

/** Whether an `Any` is null to Kotlin: it takes either empty, and Kotlin reads `undefined` as null. */
fun probe_anyNone(v: JsAny?): Boolean = v == null

/** A `str?!` is one nullable: either none reads as null, and null is written as `undefined`. */
fun probe_pairs(): String = listOf(probe.ext.pair(null), probe.ext.pair("x"), probe.ext.pair(null)).joinToString(",")

/** Whether an import's `Str?` box result of `undefined` reads as none. */
fun probe_imported(): Boolean = probe.ext.none() == null

/** Resolves, or rejects with `Busy` through reject<ProbeError>, after a timer. */
suspend fun probe_settle(ok: Boolean): String {
    delay(1.0)
    if (!ok) throw ProbeErrorException(ProbeError.Busy("later".toJsString()))
    return "settled"
}

class Counter() {
    val n: UInt get() = 7u
}

/** Box helpers: an exported class, an enum and a callback cross erased positions as boxes. */
fun probe_counter(): JsAny? = Counter().toJs()

fun probe_count(v: JsAny?): UInt = v!!.toCounter().n

fun probe_mode(n: UInt): JsAny? = (if (n == 0u) Mode.Off else Mode.Count(n)).toJs()

fun probe_modeOf(v: JsAny?): UInt = when (val m = v!!.toMode()) {
    Mode.Off -> 0u
    is Mode.Count -> m.value
}

/** An enum of literals of more than one kind: JS reads the arm's literal, and its literal is the arm. */
fun probe_digits(n: UInt): Digits = Digits.fromIndex(n.toInt())

fun probe_digitsOf(d: Digits): UInt = when (d) {
    Digits.Auto -> 1u
    Digits.True -> 2u
    Digits.Zero -> 3u
    Digits.NegOne -> 4u
}

fun probe_adder(): JsAny? = { x: UInt -> x + 1u }.toJs()

fun probe_callBoxed(f: JsAny?, x: UInt): UInt = f!!.toFnUIntToUInt()(x)

/** A `Str?` box's none, `ref.null`, which JS sees as `undefined`. */
fun probe_none(): JsString? = null

/** Writes none to a `Str?` and a `Str!` box. */
fun probe_writeNones() {
    probe.ext.seen(null)
    probe.ext.seenNull(null)
}

/** A callback returning a future is a suspend lambda, run as a task. */
suspend fun probe_asyncCallback(x: UInt): UInt = probe.ext.later({ n -> delay(1.0); n * 2u }, x).await()

/** A future parameter takes a suspend block, settled through resolve<str>. */
suspend fun probe_made(): String = probe.ext.settle { delay(1.0); "made" }.await()

/** A `u8[]` is a `ByteArray`, copied each way. */
fun probe_bytes(): UInt = probe.ext.bytes(byteArrayOf(1, 2, -6)).sumOf { it.toUByte().toUInt() }

/** An overload Kotlin's types don't tell apart from another is named by what it differs from that one in. */
@Suppress("unused")
private fun overloadNames() {
    probe.ext.tally(byteArrayOf(), 1)
    probe.ext.tally(byteArrayOf())
    probe.ext.tallyWithVec(byteArrayOf())
    probe.ext.count(listOf(1u))
    probe.ext.countWithRest(listOf(1u))
}

/** A `{@slice view}` parameter is the caller's array: what the callee wrote is in it. */
fun probe_hinted(): UInt {
    val buf = ByteArray(4)
    probe.random(buf)
    return buf.sumOf { it.toUByte().toUInt() }
}

/** An `arr<str>` is a `List<String>`. */
fun probe_words(): String = probe.ext.words(listOf("a", "b")).joinToString("")

/** A spread parameter is a vararg, and a type parameter no argument infers is dropped. */
fun probe_join(): String = probe.ext.join("-", "a", "b") + probe.ext.pick(3u)

/** Waits for a callback JS calls later, and is back on the loop after it. */
suspend fun probe_soon(): String {
    val word = awaitCallback<String> { resume -> probe.ext.soon { resume("soon") } }
    delay(1.0)
    return word
}

/** An enum's function arm is a callback Kotlin provides, of a type no parameter has. */
fun probe_listen(): String = probe.ext.listen(Listener.Call { "$it!" }, "a") + probe.ext.listen(Listener.Name("n"), "b")

/**
 * Host type arguments stay typed: a `Shelf<Str>` holds JS strings, a
 * member's `T` names its result's, and a `Shelf<Any?>` parameter takes any.
 */
suspend fun probe_generic(): String {
    val shelf = probe.ext.shelf()
    val word: JsString = shelf.first()
    val n: JsNumber = probe.ext.stock(41.toJsNumber()).await().first()
    return "$word ${n.toInt() + 1} ${probe.ext.size(shelf)}"
}

/** A future of an erased `T`, resolved by Kotlin and read back. */
suspend fun probe_attempt(): String = probe.ext.attempt { "attempted".toJsString() }.await().toString()

/**
 * A fulfilled future whose value is no `str`: `get` throws, and `await`
 * with it, the rejection enum's exception, on its `TypeError` arm.
 */
suspend fun probe_mistaken(): String {
    val plain = try {
        probe.ext.wrong().await()
    } catch (e: ErrException) {
        if (e.error is Err.TypeError) "a TypeError" else "another error"
    }
    val typed = try {
        probe.ext.wrongBusy().await()
    } catch (e: ProbeErrorException) {
        if (e.error is ProbeError.TypeError) "a TypeError" else "another error"
    }
    return "$plain, $typed"
}

/** Cancelling is a request: the future stays, and rejects as its call does. */
suspend fun probe_cancelled(): String {
    val pending = probe.ext.hang()
    delay(1.0)
    pending.cancel()
    return try {
        pending.await()
    } catch (e: ErrException) {
        "rejected (${e.message})"
    }
}

/**
 * A `Record` of import values is an erased position, so a function among
 * them crosses as its enum's box: the instance calls the Kotlin lambda.
 */
fun probe_imports(): String {
    val env = probe.ext.imports()
    env.setAt("answer", WebAssembly_ImportValue.ExportValue(WebAssembly_ExportValue.Fn { 42.toJsNumber() }).toJs())
    return probe.ext.instantiate(env)
}

/** A callback's result is an enum, whose function arm is a Kotlin lambda too. */
fun probe_reply(): String =
    probe.ext.ask({ Reply.Call { n -> n + 1u } }, "x") + " " + probe.ext.ask({ Reply.Text(it) }, "text")

/** Callbacks in an `Arr`, a box, are each given as their own box. */
fun probe_boxedCallbacks(): String {
    val fs = listOf<(String, String) -> String>({ a, b -> a + b }, { a, b -> b.uppercase() + a })
    return probe.ext.each(fs.map { it.toJs() }.toJsArray(), "a")
}

/** An export's future resolves with a Kotlin lambda. */
suspend fun probe_resolvedCallback(): (UInt) -> String {
    delay(1.0)
    return { n -> "n$n" }
}

/**
 * An enum's function arm that returns a future is a suspend lambda each
 * way: Kotlin's runs as a task that settles the future JS awaits, and
 * JS's awaits the future it returns, if it returns one.
 */
suspend fun probe_tail(): String {
    var seen = ""
    val promised = probe.ext.tail({ event -> delay(1.0); seen += event }, "a").await()
    for (awaits in listOf(true, false)) {
        val handler = probe.ext.tailHandler(awaits)
        if (handler is TailEventHandlerType.TailEventHandler) handler.value(if (awaits) "b" else "c")
    }
    return "$promised $seen ${probe.ext.tailed()}"
}

/** A function JS gives under a `?!` is called, and either empty is none. */
fun probe_touch(): String =
    (0u..2u).joinToString(" ") { n -> probe.ext.ontouchstart(n)?.invoke("a")?.toString() ?: "none" }

/** An enum's static is named under its enum, so two enums' statics of one name are two functions. */
fun probe_Hue_pick(i: UInt): UInt = i + 1u

fun probe_Tint_pick(i: UInt): UInt = i + 10u
