package tsgen.kotlin

/** A position Kotlin can't express under this profile; the member is skipped. */
class Unsupported(message: String) : Exception(message)

private fun unsupported(why: String): Nothing = throw Unsupported(why)

/**
 * Wire values ready to pass: statements to run first, then one expression
 * per value, and statements to run after the call (a `*mut T[]`'s writeback).
 */
private class Conv(val pre: List<String>, val exprs: List<String>, val post: List<String> = emptyList())

/** An `arr<T>` element as a `List`'s: its Kotlin and JS types, and the conversions of `it` (null for the identity). */
private class Elem(val kt: String, val js: String, val toJs: String?, val fromJs: String?)

/** Names the generated code uses unqualified, which a declaration must not shadow. */
private val reserved = setOf(
    "String", "Int", "Boolean", "Double", "Float", "Long", "Short", "Byte", "UInt", "ULong",
    "UByte", "UShort", "Unit", "Any", "Nothing", "Pair", "Triple", "JsAny", "List", "ByteArray", "ShortArray", "IntArray", "LongArray", "FloatArray", "DoubleArray",
    "JsString", "JsNumber", "JsBoolean", "JsBigInt", "JsArray", "JsReference",
)

/**
 * Kotlin/Wasm bindings for a lowered IR under
 * `all-host, results = single, throws = js` (see [checkProfile]).
 *
 * Two layers: `<pkg>.flat` holds one external or export per member, typed
 * by its core wire; `<pkg>` holds the typed API (external interfaces with
 * extension members, enums) calling it. Kotlin imports only from `js_code`
 * the functions it can type (`@WasmImport` takes no references, and its
 * modules become ESM imports of the glue), so every import is a `@JsFun`
 * listed in [links], to be renamed to its key in the compiled module.
 *
 * A `type interface` is no value's type, so nothing of it is bound: it is
 * an `external interface` with no member and no supertype but `JsAny`,
 * for the type argument that names it as a map
 * (`EventTarget<WebSocketEventMap>`). One no type names is not written,
 * but in a lib's bindings. A keyed member reads erased, its key a
 * `String`, and names no map.
 *
 * A struct (IR.md §4) is a `data class` of its fields, each of the type
 * JS gives it, and crosses as its tuple does: a field per wire value of
 * the tuple's, in order ([structK]). A nullable one has no layout here,
 * as a nullable tuple has none, and as a type argument or an array's
 * element it is the JS object, a `JsAny?`.
 *
 * What the IR states `@deprecated` is `@Deprecated` in the typed API, with
 * its note or `"Deprecated"` where it has none: an interface, an enum and
 * its arms, a struct and its fields, a `typealias`, a namespace's object
 * and a member, a `var`'s accessors each by their own (`@get:`, `@set:`). The bindings suppress
 * the warnings of their own uses. A module block has no Kotlin declaration,
 * what the app provides is the app's to deprecate, and `@feature` is not
 * read: every declaration is written, whatever its features.
 */
class Gen(
    private val low: Lowered,
    private val pkg: String,
    private val appPkg: String,
    private val libPkgs: Map<String, String> = emptyMap(),
) {
    private val flatPkg = "$pkg.flat"
    private val classes = LinkedHashMap<String, DeclL>()
    private val names = HashMap<String, String>()

    /** A lib declaration's path, as its lib's bindings name it (`std.Date`). */
    private val libNames = HashMap<String, String>()
    private val enums = LinkedHashMap<String, EnumL>()
    private val enumDecls = LinkedHashMap<String, DeclL>()

    /** The libs' enums, as their bindings declare them. */
    private val libEnums = HashMap<String, EnumL>()
    /** An enum with no declaration, a `T?!`, as it is first passed to JS. */
    private val enumsToJs = HashMap<String, EnumL>()

    /** The same as JS first gives it. */
    private val enumsFromJs = HashMap<String, EnumL>()

    /** Why a `T?!`'s value doesn't convert, to JS or from it: null where it does. */
    private val nestedChecks = HashMap<Pair<String, Boolean>, String?>()

    /** The `T?!` encoders (`true`) and decoders written. */
    private val nestedWritten = HashSet<Pair<String, Boolean>>()
    private val flatNames = HashSet<String>()
    private val trampolines = LinkedHashMap<String, Repr>()
    /** The `fun interface`s of recursive function types used, by spelling. */
    private val funInterfaces = LinkedHashMap<String, RecL>()
    private val calls = LinkedHashMap<String, String>()
    private val flatOut = StringBuilder()
    private val exportOut = StringBuilder()
    private val appOut = StringBuilder()
    private val appClasses = LinkedHashMap<String, MutableList<String>>()
    private var tmp = 0

    /** `js_code` import names of the `@JsFun` externals, with the import each one is. */
    val links = mutableListOf<Pair<String, Import>>()

    /** Members left out, with the reason. */
    val skipped = mutableListOf<String>()

    /** Approximations, by the member or declaration they're in. */
    private val warnings = LinkedHashSet<String>()
    private var at = ""

    /** The structs by path, a lib's among them. */
    private val structs = HashMap<String, DeclL>()

    init {
        names += declNames(low.decls)
        for (d in low.decls) if (d.kind == "class" || d.kind == "interface") classes[d.path] = d
        for (d in low.decls) if (d.kind == "struct") structs[d.path] = d
        for (d in low.decls) {
            val e = d.enum ?: continue
            if (e.path in enumDecls) continue
            names[e.path] = names.getValue(d.path)
            enums[e.path] = e
            enumDecls[e.path] = d
        }
        for (lib in low.libs) {
            val lp = libPkgs.getValue(lib.name)
            val declared = declNames(lib.decls)
            for ((path, n) in declared) if (path !in names) libNames.putIfAbsent(path, "$lp.$n")
            for (d in lib.decls) if (d.kind == "class" || d.kind == "interface") classes.putIfAbsent(d.path, d)
            for (d in lib.decls) if (d.kind == "struct") structs.putIfAbsent(d.path, d)
            for (d in lib.decls) {
                val e = d.enum ?: continue
                if (e.path !in names) libNames.putIfAbsent(e.path, "$lp.${declared.getValue(d.path)}")
                libEnums.putIfAbsent(e.path, e)
            }
        }
    }

    /** The enums with a static member, which their companions take. */
    private val staticEnums by lazy { low.members.mapNotNullTo(HashSet()) { m -> m.owner?.takeIf { it !in classes } } }

    /** An enum's declaration: none for a `T?!` or `err`. */
    private fun declOf(l: EnumL): DeclL? = enumDecls[l.path]

    /** Kotlin names for declarations: simple, or by path where simple names collide. */
    private fun declNames(decls: List<DeclL>): Map<String, String> {
        val typed = decls.filter { it.kind in setOf("class", "interface", "enum", "alias", "struct") }
        val count = typed.groupingBy { sanitize(it.name) }.eachCount()
        return typed.associate { d ->
            val simple = sanitize(d.name)
            val n = if (count[simple] == 1) simple else sanitize(d.path)
            d.path to if (n in reserved) "${n}_" else n
        }
    }

    private fun typeName(path: String) = names[path] ?: libNames[path] ?: sanitize(path)

    /** The declarations a type of the bindings names, by path. */
    private val named = HashSet<String>()

    /** A type reference: lib types are already package-qualified. */
    private fun typeRef(path: String): String {
        named += path
        return if (path in libNames) typeName(path) else qual + typeName(path)
    }

    /**
     * The package prefix for type references, set where nested names can
     * shadow them: an enum arm named like its payload's type.
     */
    private var qual = ""

    /** Erased type parameters as `JsAny?`, outside any generic scope. */
    private var eraseToAny = false

    /**
     * Set for a value going to JS, whose type arguments are `out`
     * projections: JS only reads it, so a `Request<JsAny?, Cf>` passes where
     * a `Request<JsAny?, JsAny?>` is asked for, as it does in TypeScript.
     */
    private var projecting = false

    private fun <R> projected(on: Boolean = true, f: () -> R): R {
        val outer = projecting
        projecting = on
        try {
            return f()
        } finally {
            projecting = outer
        }
    }

    private fun projection(t: String) = if (!projecting) t else if (t == "JsAny?") "*" else "out $t"

    /** A host class as a type, with the type arguments its reference names: one it doesn't is erased. */
    private fun hostType(path: String, args: List<TArg>): String {
        val ps = classes[path]?.tparams.orEmpty()
        if (ps.isEmpty()) return typeRef(path)
        return typeRef(path) + ps.indices.joinToString(prefix = "<", postfix = ">") { i ->
            projection(args.getOrNull(i)?.let { targ(it) } ?: erased(ps[i]))
        }
    }

    private fun hostType(r: Repr) = hostType(r.path, r.args)

    /**
     * A type argument as the JS reference type it is; `JsAny?` for a type
     * parameter out of scope, and for a value Kotlin has no reference type
     * for (an enum, a future, an exported class).
     */
    private fun targ(a: TArg): String {
        val t = when (a.of) {
            "param" -> if (eraseToAny) return "JsAny?" else sanitize(a.name!!)
            "class", "interface" ->
                if (classes[a.path]?.let { it.kind == "class" && it.export } == true) return "JsAny?" else hostType(a.path!!, a.args)
            "box" -> when (a.inner) {
                "str" -> "JsString"
                "bigint" -> "JsBigInt"
                "bool" -> "JsBoolean"
                "i64", "u64" -> return "JsAny?"
                else -> "JsNumber"
            }
            // A tuple is a JS array, of its elements' type when they share one.
            "array", "tuple" -> "JsArray<${projection(a.args.map { targ(it) }.distinct().singleOrNull() ?: "JsAny?")}>"
            else -> return "JsAny?"
        }
        return t + if (a.nullable) "?" else ""
    }

    private val erasing = mutableSetOf<TParam>()

    /** A type parameter's erasure: its default when that's a JS reference, else `JsAny?`. */
    private fun erased(p: TParam): String {
        val d = p.default ?: return "JsAny?"
        if (d.kind != "host" || d.of == "future" || !erasing.add(p)) return "JsAny?"
        try {
            return kt(d)
        } finally {
            erasing.remove(p)
        }
    }

    private fun fresh(p: String) = "$p${tmp++}"

    /** Element types whose `vararg` would be an experimental unsigned array. */
    private val unsignedKt = setOf("UByte", "UShort", "UInt", "ULong")

    private fun opt(r: Repr) = if (r.nullable) "?" else ""

    private fun scalarKt(s: String) = when (s) {
        "bool" -> "Boolean"
        "i8" -> "Byte"
        "u8" -> "UByte"
        "i16" -> "Short"
        "u16" -> "UShort"
        "i32" -> "Int"
        "u32" -> "UInt"
        "i53", "u53", "i64" -> "Long"
        "u64" -> "ULong"
        "f16", "f32" -> "Float"
        "f64" -> "Double"
        else -> unsupported("scalar $s")
    }

    private fun sTo(s: String, e: String) = when (s) {
        "bool" -> "(if ($e) 1 else 0)"
        "i8", "u8", "i16", "u16", "u32" -> "$e.toInt()"
        "u64" -> "$e.toLong()"
        else -> e
    }

    /** `e?.let { <to wire> }`, or just `e` when the conversion is the identity. */
    private fun orElse(e: String, s: String) = sTo(s, "it").let { if (it == "it") e else "$e?.let { $it }" }

    private fun sFrom(s: String, w: String) = when (s) {
        "bool" -> "($w != 0)"
        "i8" -> "$w.toByte()"
        "u8" -> "$w.toUByte()"
        "i16" -> "$w.toShort()"
        "u16" -> "$w.toUShort()"
        "u32" -> "$w.toUInt()"
        "u64" -> "$w.toULong()"
        else -> w
    }

    private fun sLit(s: String, n: Long) = when (s) {
        "i8" -> "($n).toByte()"
        "u8" -> "${n}u.toUByte()"
        "i16" -> "($n).toShort()"
        "u16" -> "${n}u.toUShort()"
        "i32" -> "$n"
        "u32" -> "${n}u"
        "i64" -> "${n}L"
        "u64" -> "${n}uL"
        else -> unsupported("carrier $s")
    }

    /**
     * A constant's number as a literal of its scalar's Kotlin type, which a
     * `const val` takes. The least `Int` and `Long` have no literal.
     */
    private fun constLit(s: String, v: Number): String = when (s) {
        "i8", "i16", "i32" -> if (v.toLong() == Int.MIN_VALUE.toLong()) "Int.MIN_VALUE" else "$v"
        "i53", "u53", "i64" -> if (v.toLong() == Long.MIN_VALUE) "Long.MIN_VALUE" else "${v}L"
        "u8", "u16", "u32" -> "${v}u"
        "u64" -> "${v}uL"
        "f16", "f32" -> "${v.toFloat()}f"
        "f64" -> "${v.toDouble()}"
        else -> unsupported("a constant of `$s`")
    }

    private fun wireKt(w: String) = when (w) {
        "i32" -> "Int"
        "i64" -> "Long"
        "f32" -> "Float"
        "f64" -> "Double"
        "externref" -> "JsAny?"
        else -> unsupported("wire type $w (Kotlin externals take only primitives and externref)")
    }

    private fun zero(w: String) = when (w) {
        "i32" -> "0"
        "i64" -> "0L"
        "f32" -> "0f"
        "f64" -> "0.0"
        else -> "null"
    }

    private fun niche(n: Long, w: String) = when {
        w == "i32" && n == Int.MIN_VALUE.toLong() -> "Int.MIN_VALUE"
        w == "i64" && n == Long.MIN_VALUE -> "Long.MIN_VALUE"
        w == "i64" -> "${n}L"
        else -> "$n"
    }

    private fun erasedName(r: Repr) = sanitize(r.bare)

    private val armNames = java.util.IdentityHashMap<EnumL, Map<String, String>>()

    /** The Kotlin name of an arm of `e`: two arms spelt as one name are numbered. */
    private fun armKt(e: EnumL, a: ArmL): String = armNames.getOrPut(e) {
        val used = HashSet<String>()
        e.arms.associate { arm ->
            val base = sanitize(arm.name)
            arm.name to q(sequenceOf(base).plus(generateSequence(2) { it + 1 }.map { "$base$it" }).first { used.add(it) })
        }
    }[a.name] ?: q(sanitize(a.name))

    private fun enumKt(e: EnumL): String {
        if (e.path in libNames) return if (e.origin == "nested") kt(nestedValue(e)).removeSuffix("?") + "?" else typeName(e.path)
        enums.putIfAbsent(e.path, declOf(e)?.enum ?: e)
        if (e.origin == "nested") return kt(nestedValue(e)).removeSuffix("?") + "?"
        return qual + if (e.origin == "err") "Err" else typeName(e.path)
    }

    private fun noteToJs(l: EnumL) {
        if (declOf(l) == null && enumsToJs.putIfAbsent(l.path, l) != null) return
        for (a in l.arms) for (p in a.payload) if (p.kind == "enum") noteToJs(p.enum)
    }

    private fun noteFromJs(l: EnumL) {
        if (declOf(l) != null || enumsFromJs.putIfAbsent(l.path, l) != null) return
        for (a in l.arms) for (p in a.payload) if (p.kind == "enum") noteFromJs(p.enum)
    }

    /**
     * An enum's layout as Kotlin passes it to JS, where a function arm is
     * one Kotlin provides: its declaration's `boxed`, whichever way the
     * enum is first met.
     */
    private fun toJs(l: EnumL): EnumL = declOf(l)?.let { EnumL.from(it.boxed) } ?: enumsToJs[l.path] ?: l

    /** An enum's layout as JS gives it, whichever way the enum is first met. */
    private fun fromJs(l: EnumL): EnumL = (if (declOf(l) != null) null else enumsFromJs[l.path]) ?: l

    /**
     * A `T?!` has an encoder where it is passed to JS and a decoder where
     * JS gives it, each from that way's layout ([enumText]). The member
     * that names one whose value doesn't convert is skipped here, with the
     * reason.
     */
    private fun checkNested(l: EnumL, to: Boolean) {
        val key = l.path to to
        if (key !in nestedChecks) {
            // Null while it is checked, for a value that names its own enum.
            nestedChecks[key] = null
            val outer = eraseToAny
            val n = tmp
            eraseToAny = true
            nestedChecks[key] = try {
                val v = nestedValue(if (to) toJs(l) else fromJs(l))
                if (to) toWire(v, "v") else fromWire(v, v.wire.indices.map { "s$it" })
                null
            } catch (e: Unsupported) {
                e.message
            } finally {
                eraseToAny = outer
                tmp = n
            }
        }
        nestedChecks[key]?.let { unsupported(it) }
    }

    /** Whether a member names a `T?!`'s encoder (`to`) or decoder, which its value converts for. */
    private fun nestedNamed(l: EnumL, to: Boolean) = (l.path to to).let { it in nestedChecks && nestedChecks[it] == null }

    /**
     * Notes the functions Kotlin provides in what a box holds. A box is
     * passed as the JS value it is, with a function in it as its own box,
     * so each needs its trampoline and its `toJs()`.
     */
    private fun provides(r: Repr) {
        when (r.kind) {
            "rec" -> if (r.provided != null) provides(unrolled(r))
            "fn" -> if (r.provided != null) trampolines.putIfAbsent(r.fnName, r)
            "array" -> provides(r.elem)
            "tuple" -> r.elems.forEach { provides(it) }
            "enum" -> r.enum.arms.forEach { a -> a.payload.forEach { provides(it) } }
            "host" -> when (r.of) {
                "box" -> r.boxed?.let { provides(it) }
                "future" -> provides(r.resolved)
            }
        }
    }

    /** The `T?` of a `T?!`. */
    private fun nestedValue(e: EnumL) = e.arms.first { it.name == "Value" }.payload[0]

    private fun appClass(path: String) = "$appPkg.${typeName(path)}"

    /**
     * An `arr<T>` element a `List` holds, converted one by one: strings,
     * scalars and JS references. Any other element leaves the array a
     * `JsArray` of [jsElem].
     */
    private fun elem(r: Repr): Elem? {
        val e = when (r.kind) {
            "str" -> Elem("String", "JsString", "it.toJsString()", "it.toString()")
            "scalar" -> when (val s = r.scalar) {
                "bool" -> Elem("Boolean", "JsBoolean", "it.toJsBoolean()", "it.toBoolean()")
                "f64" -> Elem("Double", "JsNumber", "it.toJsNumber()", "it.toDouble()")
                "f16", "f32" -> Elem("Float", "JsNumber", "it.toDouble().toJsNumber()", "it.toDouble().toFloat()")
                "i32" -> Elem("Int", "JsNumber", "it.toJsNumber()", "it.toInt()")
                "i8", "u8", "i16", "u16" -> Elem(scalarKt(s), "JsNumber", "it.toInt().toJsNumber()", sFrom(s, "it.toInt()"))
                "u32" -> Elem("UInt", "JsNumber", "it.toDouble().toJsNumber()", "it.toDouble().toUInt()")
                "i53", "u53" -> Elem("Long", "JsNumber", "it.toDouble().toJsNumber()", "it.toDouble().toLong()")
                else -> return null
            }
            "bigint" -> if (r.carrier == "host") Elem("JsBigInt", "JsBigInt", null, null) else return null
            "host" -> when (r.of) {
                "class", "interface" -> hostType(r).let { Elem(it, it, null, null) }
                "any" -> return Elem("JsAny?", "JsAny?", null, null)
                "box" -> boxKt(r.inner).let { Elem(it, it, null, null) }
                else -> return null
            }
            "erased" -> (if (eraseToAny) "JsAny?" else erasedName(r)).let { Elem(it, it, null, null) }
            "array" -> {
                if (r.nullable) return null
                val i = elem(r.elem) ?: return null
                Elem("List<${i.kt}>", "JsArray<${i.js}>", listToJs(i, "it"), listFromJs(i, "it"))
            }
            else -> return null
        }
        if (!r.nullable) return e
        return Elem(e.kt.removeSuffix("?") + "?", e.js.removeSuffix("?") + "?", e.toJs?.let { "it?.let { $it }" }, e.fromJs?.let { "it?.let { $it }" })
    }

    private fun listToJs(e: Elem, v: String) = (e.toJs?.let { "$v.map { $it }" } ?: v) + ".toJsArray()"

    private fun listFromJs(e: Elem, v: String) = "$v.toList()" + (e.fromJs?.let { ".map { $it }" } ?: "")

    /** The JS-level type of an `arr<T>` element, as a `JsArray` argument. */
    private fun jsElem(r: Repr): String = when (r.kind) {
        "str", "scalar" -> boxKt(r)
        "host" -> when (r.of) {
            "class", "interface" -> hostType(r)
            "box" -> boxKt(r.inner)
            else -> "JsAny"
        }
        else -> "JsAny"
    } + "?"

    private fun boxKt(inner: Repr) = when (inner.kind) {
        "str" -> "JsString"
        "bigint" -> "JsBigInt"
        "scalar" -> when (inner.scalar) {
            "bool" -> "JsBoolean"
            "i64", "u64" -> "JsAny"
            else -> "JsNumber"
        }
        else -> "JsAny"
    }

    /**
     * The `fun interface` a function type a recursive alias reaches again
     * declares: Kotlin's function types can't name themselves.
     */
    private fun recOf(r: Repr): RecL? =
        if (r.kind == "fn" || r.kind == "rec") low.recs[r.fnName] else null

    private fun funInterface(rec: RecL): String {
        funInterfaces.putIfAbsent(rec.ty, rec)
        return sanitize(rec.name)
    }

    /** A `rec` as the function layout it stands for. */
    private fun unrolled(r: Repr): Repr {
        val rec = low.recs[r.fnName] ?: unsupported("`${r.ty}` (rec) with no layout")
        val base = if (r.provided != null) rec.toJs else rec.toLang
        return Repr(base.ty, base.wire, base.kind, r.nullable, base.m)
    }

    /** The Kotlin type of a value. */
    private fun kt(r: Repr): String = recOf(r)?.let { funInterface(it) + opt(r) } ?: when (r.kind) {
        "unit" -> "Unit"
        // The bridge throws if a `never` call returns.
        "never" -> "Nothing"
        "scalar" -> scalarKt(r.scalar) + opt(r)
        "str" -> "String" + opt(r)
        "vec" -> vecKt(r.vecElem) + opt(r)
        "view" -> if (r.lent) vecKt(r.vecElem) + opt(r) else unsupported("`${r.ty}` over a linear memory")
        // The host carrier's bigint is the JS bigint itself.
        "bigint" -> if (r.carrier == "host") "JsBigInt" + opt(r) else unsupported("`bigint` on the ${r.carrier} carrier")
        // A `JsArray` and a `Future` are invariant: what they hold stays exact.
        "array" -> (elem(r.elem)?.let { "List<${it.kt}>" } ?: "JsArray<${projected(false) { jsElem(r.elem) }}>") + opt(r)
        "tuple" -> {
            if (r.nullable) unsupported("a nullable tuple")
            val e = r.elems.map { kt(it) }
            if (structOf(r) != null) typeRef(r.bare) else "${tupleClass(e.size)}<${e.joinToString()}>"
        }
        "enum" -> {
            val k = enumKt(r.enum)
            if (r.enum.origin == "nested") k else k + opt(r)
        }
        "host" -> when (r.of) {
            "class", "interface" -> hostType(r) + opt(r)
            "any" -> "JsAny?"
            "box" -> boxKt(r.inner) + opt(r)
            "future" -> "tsgen.runtime.Future<${projected(false) { kt(r.value) }}>" + opt(r)
            else -> unsupported("host ${r.of}")
        }
        "handle" -> appClass(r.handleClass) + opt(r)
        "fn" -> fnKt(r).let { if (r.nullable) "($it)?" else it }
        // A type parameter is a Kotlin `T : JsAny?`, which admits null
        // already: only a written empty adds one.
        "erased" -> if (eraseToAny) "JsAny?" else erasedName(r) + opt(r)
        else -> unsupported("`${r.ty}` (${r.kind})")
    }

    private fun isFuture(r: Repr) = r.kind == "host" && r.of == "future"

    /**
     * A function type. One the language provides that returns a future is
     * a `suspend` function, run as a task that settles the future.
     */
    private fun fnKt(r: Repr): String =
        if (r.provided != null && isFuture(r.fnResult)) suspendKt(r)
        else projected(false) { "(${r.fnParams.joinToString { kt(it) }}) -> ${kt(r.fnResult)}" }

    /** A function that returns a future as a `suspend` function of the future's value. */
    private fun suspendKt(r: Repr): String = projected(false) {
        "suspend (${r.fnParams.joinToString { kt(it) }}) -> ${kt(r.fnResult.value)}"
    }

    /**
     * Whether an enum's arm holds a function from JS (`held`) as the
     * `suspend` function Kotlin provides for it (`to`), so the arm has one
     * type both ways. The one from JS is adapted ([suspending]): it awaits
     * the future JS returns. Where JS may return none, the value has to
     * have a none of its own, `Unit` or null.
     */
    private fun suspends(held: Repr, to: Repr): Boolean {
        if (held.kind != "fn" || to.kind != "fn" || held.nullable || held.provided != null || to.provided == null) return false
        val res = held.fnResult
        if (recOf(held) != null || !isFuture(res)) return false
        if (res.nullable && res.value.kind != "unit" && !kt(res.value).endsWith("?")) return false
        return suspendKt(held) == kt(to)
    }

    /** `g`, a function from JS that returns a future, as a `suspend` lambda. */
    private fun suspending(held: Repr, g: String): String {
        val ps = held.fnParams.indices.map { "a$it" }
        return "{ ${ps.joinToString()} -> $g(${ps.joinToString()})${if (held.fnResult.nullable) "?" else ""}.await() }"
    }

    /** Whether an arm that holds `held` takes what Kotlin gives for it, `to`. */
    private fun passes(held: Repr, to: Repr) = suspends(held, to) || kt(held) == kt(to)

    /** An arm's payloads as its enum's declaration lays them out, as JS gives them. */
    private fun heldArm(l: EnumL, a: ArmL): ArmL? =
        (declOf(l)?.enum ?: libEnums[l.path])?.arms?.firstOrNull { it.index == a.index }

    private val futureFactories = HashMap<String, String>()
    private val futureOut = StringBuilder()

    /**
     * `futureOfT(block)`: a `future<T>` the language makes, by running
     * `block` as a task, as [futureExport] does for an export.
     */
    private fun futureFactory(r: Repr): String = futureFactories.getOrPut(r.bare) {
        val base = "futureOf" + upperFirst(sanitize(r.value.ty))
        var name = base
        var i = 2
        while (name in futureFactories.values) name = "${base}_${i++}"
        val f = Repr(r.ty, r.wire, r.kind, false, r.m)
        val outer = eraseToAny
        eraseToAny = true
        try {
            val body = futureExport(f, "block()").dropLast(1) + "return ${fromWire(f, listOf("future"))}"
            futureOut.append("/** A `${f.ty}` that runs `block` as a task and settles with its outcome. */\n")
                .append(block("fun $name(block: suspend () -> ${kt(f.value)}): ${kt(f)}", body, 0)).append('\n')
        } finally {
            eraseToAny = outer
        }
        name
    }

    /** A Kotlin value `e` (evaluated more than once) as its wire values. */
    private fun toWire(r: Repr, e: String): Conv {
        if (r.kind == "rec") return toWire(unrolled(r), e)
        val n = r.nullable
        val one = { x: String -> Conv(emptyList(), listOf(x)) }
        return when (r.kind) {
            "scalar" -> when {
                !n -> one(sTo(r.scalar, e))
                r.niche != null -> one("(${orElse(e, r.scalar)} ?: ${niche(r.niche!!, r.wire[0])})")
                else -> Conv(emptyList(), listOf("(if ($e == null) 0 else 1)", "(${orElse(e, r.scalar)} ?: ${zero(r.wire[1])})"))
            }
            "str" -> one(if (n) "$e?.toJsString()" else "$e.toJsString()")
            "vec", "view" -> {
                if (r.kind == "view" && !r.lent) unsupported("`${r.ty}` over a linear memory")
                val ta = typedArray(r.vecElem)
                val made = if (n) "$e?.let { tsgen.runtime.typedArray(\"$ta\", it) }" else "tsgen.runtime.typedArray(\"$ta\", $e)"
                if (r.kind != "view" || r.m["mutable"] != true) one(made) else {
                    val t = fresh("v")
                    val back = "tsgen.runtime.copyInto($t, $e)"
                    Conv(listOf("val $t = $made"), listOf(t), listOf(if (n) "if ($t != null && $e != null) $back" else back))
                }
            }
            "array" -> elem(r.elem)?.let { one(if (n) "$e?.let { ${listToJs(it, "it")} }" else listToJs(it, e)) } ?: one(e)
            "erased", "bigint" -> one(e)
            "host" -> when (r.of) {
                "future" -> one(if (n) "$e?.raw" else "$e.raw")
                "box" -> {
                    r.boxed?.let { provides(it) }
                    one(e)
                }
                else -> one(e)
            }
            "tuple" -> {
                if (n) unsupported("a nullable tuple")
                val fields = structOf(r)?.fields
                val parts = r.elems.mapIndexed { i, t -> toWire(t, "$e.${fields?.get(i)?.let(::q) ?: tupleField(i)}") }
                Conv(parts.flatMap { it.pre }, parts.flatMap { it.exprs }, parts.flatMap { it.post })
            }
            "enum" -> {
                val l = r.enum
                enumKt(l)
                noteToJs(l)
                if (l.origin == "nested") checkNested(l, true)
                when {
                    l.origin == "nested" || l.shape == "payload" -> {
                        val t = fresh("w")
                        Conv(listOf("val $t = ${encoder(l)}($e)"), listOf("$t.arm") + l.slots.indices.map { "$t.s$it" })
                    }
                    l.shape == "index" -> one(if (n) "($e?.index ?: 0)" else "$e.index")
                    else -> {
                        val c = l.carrierScalar!!
                        if (!n) one(sTo(c, "$e.value"))
                        else Conv(emptyList(), listOf("(if ($e == null) 0 else 1)", "($e?.let { ${sTo(c, "it.value")} } ?: ${zero(r.wire[1])})"))
                    }
                }
            }
            "handle" -> one(if (n) "$e?.toJsReference()" else "$e.toJsReference()")
            "fn" -> {
                if (r.provided == null) unsupported("a JS function passed back to JS")
                trampolines.putIfAbsent(r.fnName, r)
                one(if (n) "$e?.toJsReference()" else "$e.toJsReference()")
            }
            else -> unsupported("`${r.ty}` (${r.kind}) as an argument")
        }
    }

    /** Wire values `ws` as a Kotlin value of `r`. */
    private fun fromWire(r: Repr, ws: List<String>): String {
        if (r.kind == "rec") return fromWire(unrolled(r), ws)
        val n = r.nullable
        val w = ws.firstOrNull() ?: ""
        val cast = { t: String -> if (n) "$w?.unsafeCast<$t>()" else "$w!!.unsafeCast<$t>()" }
        return when (r.kind) {
            "scalar" -> when {
                !n -> sFrom(r.scalar, w)
                r.niche != null -> "$w.let { if (it == ${niche(r.niche!!, r.wire[0])}) null else ${sFrom(r.scalar, "it")} }"
                else -> "(if ($w == 0) null else ${sFrom(r.scalar, ws[1])})"
            }
            "str" -> if (n) "$w?.unsafeCast<JsString>()?.toString()" else "$w!!.unsafeCast<JsString>().toString()"
            "vec" -> {
                val read = "tsgen.runtime.${vecKt(r.vecElem).replaceFirstChar { it.lowercase() }}"
                if (n) "$w?.let { $read(it) }" else "$read($w!!)"
            }
            "bigint" -> cast("JsBigInt")
            "array" -> elem(r.elem)?.let {
                val list = listFromJs(it, "a")
                if (n) "$w?.unsafeCast<JsArray<${it.js}>>()?.let { a -> $list }" else "$w!!.unsafeCast<JsArray<${it.js}>>().let { a -> $list }"
            } ?: cast(kt(r).removeSuffix("?"))
            "host" -> when (r.of) {
                "class", "interface" -> cast(hostType(r))
                "any" -> w
                "box" -> cast(boxKt(r.inner))
                "future" -> {
                    // A future whose `get<T>` Kotlin can't import can still be passed on or cancelled.
                    // The option's flag is the result, so the value is all spilled: its
                    // slots are popped whether or not it's present.
                    val pre = mutableListOf<String>()
                    val ws = spilled(getCall(r), listOf("i32"), r.value.wire, pre)
                    val value = when (r.value.kind) {
                        "unit" -> "tsgen.runtime.Fulfilled(Unit)"
                        "never" -> "error(\"a never future resolved\")"
                        else -> "tsgen.runtime.Fulfilled(${fromWire(r.value, ws.drop(1))})"
                    }
                    val get = "{ f -> ${(pre + "if (${ws[0]} == 0) null else $value").joinToString("; ")} }"
                    val rejection = "{ f -> ${errors(r.rejection).futureError(r.errorOp)}(f) }"
                    val t = "tsgen.runtime.Future<${kt(r.value)}>"
                    if (n) "$w?.let { $t(it, $get, $rejection) }" else "$t($w!!, $get, $rejection)"
                }
                else -> unsupported("host ${r.of}")
            }
            "tuple" -> {
                if (n) unsupported("a nullable tuple")
                var i = 0
                val parts = r.elems.map { t ->
                    val k = t.wire.size
                    fromWire(t, ws.subList(i, i + k)).also { i += k }
                }
                (if (structOf(r) != null) typeRef(r.bare) else tupleClass(parts.size)) + "(${parts.joinToString()})"
            }
            "enum" -> {
                val l = r.enum
                val name = enumKt(l)
                noteFromJs(l)
                if (l.origin == "nested") checkNested(l, false)
                when {
                    l.origin == "nested" -> "${decoder(l)}(${ws.joinToString()})"
                    l.shape == "payload" -> "${decoder(l)}(${ws.joinToString()})" + if (n) "" else "!!"
                    l.shape == "index" -> if (n) "(if ($w == 0) null else $name.fromIndex($w))" else "$name.fromIndex($w)"
                    else -> {
                        val c = l.carrierScalar!!
                        if (n) "(if ($w == 0) null else $name(${sFrom(c, ws[1])}))" else "$name(${sFrom(c, w)})"
                    }
                }
            }
            "handle" -> {
                val t = "JsReference<${appClass(r.handleClass)}>"
                if (n) "$w?.unsafeCast<$t>()?.get()" else "$w!!.unsafeCast<$t>().get()"
            }
            "fn" -> {
                if (r.provided != null) unsupported("a language function received back")
                val call = callImport(r)
                val ps = r.fnParams.mapIndexed { i, p -> "a$i: ${kt(p)}" }
                val convs = r.fnParams.mapIndexed { i, p -> toWire(p, "a$i") }
                val args = (listOf("f") + convs.flatMap { it.exprs }).joinToString()
                val res = r.fnResult
                val callExpr = "$flatPkg.$call($args)"
                val op = r.op!!
                val pre = convs.flatMap { it.pre }.toMutableList()
                val ws = spilled(callExpr, op.coreResults, op.coreSpill, pre)
                val last = when (res.kind) {
                    "unit" -> null
                    "never" -> "error(\"a never call returned\")"
                    else -> fromWire(res, ws)
                }
                val body = (pre + convs.flatMap { it.post } + listOfNotNull(last)).joinToString("; ")
                val sam = recOf(r)?.let { funInterface(it) + " " } ?: ""
                val lambda = "{ f -> $sam{ ${ps.joinToString()} -> $body } }"
                if (n) "$w?.let $lambda" else "$w!!.let $lambda"
            }
            "erased" -> "($w as ${kt(r)})"
            else -> unsupported("`${r.ty}` (${r.kind}) as a result")
        }
    }

    private fun flatName(base: String): String {
        val name = sanitize(base)
        var n = name
        var i = 2
        while (!flatNames.add(n)) n = name + "_" + i++
        return n
    }

    /** A `<pkg>.flat` external for an import, named `fname`. */
    private fun flatImport(fname: String, imp: Import, params: List<String>, results: List<String>, doc: String): String {
        val ps = params.mapIndexed { i, w -> "p$i: ${wireKt(w)}" }
        val res = results.firstOrNull()?.let { ": ${wireKt(it)}" } ?: ""
        links += "$flatPkg.$fname" to imp
        val js = "(${params.indices.joinToString { "p$it" }}) => { throw new Error('ts-gen: unlinked import') }"
        val ann = "/** ${imp.module} ${imp.name.replace("*/", "*&#47;")} */\n@JsFun(${lit(js)})"
        return "$doc$ann\nexternal fun $fname(${ps.joinToString()})$res\n"
    }

    /**
     * A language-created future for an export: `new` makes the future and
     * its resolver, and a task on the main loop settles it with `resolve<T>`
     * or `reject<E>`.
     */
    private fun futureExport(f: Repr, call: String): List<String> {
        val v = f.resolved
        val new = futureOp(f.futureNew, emptyList(), listOf("externref"))
        val resolve = futureOp(f.resolve, listOf("externref") + v.wire, emptyList())
        val reject = errors(f.rejection).reject(f.reject)
        val settle = if (v.kind == "unit" || v.kind == "never") "$flatPkg.$resolve(resolver)" else {
            val c = toWire(v, "r")
            (c.pre + "$flatPkg.$resolve(${(listOf("resolver") + c.exprs).joinToString()})").joinToString("; ")
        }
        return listOf(
            "val future = $flatPkg.$new()",
            "val resolver = ${pop("externref")}",
            "tsgen.runtime.Loop.main.launch({ $call }) { o -> o.fold({ r -> $settle }, { e -> $reject(resolver, e) }) }",
            "return future",
        )
    }

    /**
     * `get<T>` of a future, on `f`: whether it's fulfilled, with the value's
     * slots left to pop. A resolution that isn't a `T` throws from it, as
     * the rejection enum's exception.
     */
    private fun getCall(r: Repr): String {
        val name = gets.getOrPut(r.get.name) {
            flatName("get_${r.value.ty}" + r.rejection.let { if (it.origin == "err") "" else "_${it.path}" }).also {
                flatOut.append(flatImport(it, r.get, listOf("externref"), listOf("i32"), "")).append('\n')
            }
        }
        return guarded("$flatPkg.$name(f)", r.getThrows)
    }

    private val gets = HashMap<String, String>()

    private fun callImport(r: Repr): String {
        val ty = r.fnName
        calls[ty]?.let { return it }
        val op = r.op ?: unsupported("no call operation for `$ty`")
        val name = flatName("call_$ty")
        flatOut.append(flatImport(name, r.call, op.coreParams, op.coreResults, "")).append('\n')
        calls[ty] = name
        return name
    }

    private fun exportAnn(name: String, wires: List<String>) =
        if (wires.none { it == "externref" }) "@WasmExport(${lit(name)})" else "@JsExport\n@JsName(${lit(name)})"

    private fun tparamDecl(names: List<String>) =
        if (names.isEmpty()) "" else "<${names.joinToString { "${sanitize(it)} : JsAny?" }}> "

    private fun ownerType(d: DeclL) =
        typeName(d.path) + if (d.tparams.isEmpty()) "" else "<${d.tparams.joinToString { sanitize(it.name) }}>"

    /** The typed body of an import: converts the parameters, calls `flat`, converts the result. */
    private fun importBody(m: MemberL, sig: Sig, fname: String, args: Map<Int, String>, receiver: String, resultType: String? = null): List<String> {
        val pre = mutableListOf<String>()
        val post = mutableListOf<String>()
        val wires = mutableListOf<String>()
        for (p in sig.params) {
            when (p.role) {
                "this" -> wires += receiver
                "param" -> {
                    val c = toWire(p.repr!!, args.getValue(p.index!!))
                    pre += c.pre
                    wires += c.exprs
                    post += c.post
                }
                else -> unsupported("an import position `${p.role}`")
            }
        }
        val call = guarded("$flatPkg.$fname(${wires.joinToString()})", sig.throws)
        val res = sig.results.firstOrNull()?.repr
        val ws = spilled(call, sig.coreResults, sig.coreSpill, pre)
        if (res?.kind == "never") return pre + "error(\"a never call returned\")"
        val read = if (resultType != null) "${ws[0]}!!.unsafeCast<$resultType>()" else res?.let { fromWire(it, ws) }
        return pre + post + listOfNotNull(read?.let { "return $it" })
    }

    private val boxImports = HashMap<String, String>()

    /** The flat external of a box helper's op, declared once. */
    private fun boxImport(op: BoxOp): String = "$flatPkg." + boxImports.getOrPut("${op.import.module} ${op.import.name}") {
        val base = if (op.import.module == "tw:box") "box_" else "unbox_"
        flatName(base + op.import.name).also { flatOut.append(flatImport(it, op.import, op.params, op.results, "")).append('\n') }
    }

    /** Pops of `("tw:ret", vt)`, and pushes of `("tw:ret", "push:vt")`, by value type. */
    private val pops = HashMap<String, String>()
    private val pushes = HashMap<String, String>()

    /** Slot `vt` of the last spilled result. */
    private fun pop(vt: String): String = "$flatPkg." + pops.getOrPut(vt) {
        flatName("ret_$vt").also { flatOut.append(flatImport(it, Import("tw:ret", vt), emptyList(), listOf(vt), "")).append('\n') }
    } + "()"

    private fun push(vt: String, e: String): String = "$flatPkg." + pushes.getOrPut(vt) {
        flatName("ret_push_$vt").also { flatOut.append(flatImport(it, Import("tw:ret", "push:$vt"), listOf(vt), emptyList(), "")).append('\n') }
    } + "($e)"

    /**
     * `call` as statements appended to `pre`, and an expression for each of
     * its wire values: slot 0 is the call's result, and slots 1.. are
     * popped right after it, in slot order.
     */
    private fun spilled(call: String, results: List<String>, spill: List<String>, pre: MutableList<String>): List<String> {
        if (results.isEmpty()) {
            pre += call
            return emptyList()
        }
        val r = fresh("r")
        pre += "val $r = $call"
        return listOf(r) + spill.map { vt -> fresh("s").also { pre += "val $it = ${pop(vt)}" } }
    }

    /**
     * Returns wire values `ws` from a Kotlin function whose core results are
     * `results` then `spill`: slots 1.. are pushed in slot order, then slot 0
     * is returned. Every value is computed before the first push.
     */
    private fun returned(ws: List<String>, results: List<String>, spill: List<String>): List<String> {
        if (results.isEmpty()) return emptyList()
        if (ws.size != 1 + spill.size) unsupported("a result of ${ws.size} values for ${1 + spill.size} slots")
        if (spill.isEmpty()) return listOf("return ${ws[0]}")
        val vs = ws.map { fresh("w") }
        return vs.zip(ws).map { (v, e) -> "val $v = $e" } + spill.mapIndexed { i, vt -> push(vt, vs[i + 1]) } + "return ${vs[0]}"
    }

    /** `call`, rethrowing a JS exception as the typed exception of `t`. */
    private fun guarded(call: String, t: ThrowsL?): String {
        if (t == null) return call
        return "try { $call } catch (e: kotlin.js.JsException) { throw ${errors(t.enum).raise(t.read)}(e) }"
    }

    /** The typed exception of a `throws` or rejection enum, and its conversions through the protocol. */
    private inner class Errors(val l: EnumL) {
        val base = sanitize(if (l.origin == "err") "Err" else typeName(l.path))
        val exception = "${base}Exception"
        val text = StringBuilder()
        private val made = HashMap<String, String>()

        init {
            val name = enumKt(l)
            val fallback = l.arms.firstOrNull { it.fallback && it.payload.size == 1 && it.payload[0].kind == "host" && it.payload[0].of == "box" }
            val message = if (l.arms.all { it.payload.size == 1 && it.payload[0].kind == "host" && it.payload[0].of == "box" }) {
                "when (error) {\n" + l.arms.joinToString("") { "    is $name.${armKt(l, it)} -> error.value.toString()\n" } + "}"
            } else "error.toString()"
            text.append("/** `${l.path}`, thrown across the boundary. */\n")
            text.append("class $exception(val error: $name) : kotlin.Exception(${base.replaceFirstChar { it.lowercase() }}Message(error))\n\n")
            text.append("private fun ${base.replaceFirstChar { it.lowercase() }}Message(error: $name): String = $message\n\n")
            text.append("/** `e` as `${l.path}`: its own error, or the fallback arm with its message. */\n")
            val other = if (fallback == null) "throw e" else "$name.${armKt(l, fallback)}((e.message ?: e.toString()).toJsString())"
            text.append("fun to$base(e: kotlin.Throwable): $name = if (e is $exception) e.error else $other\n\n")
        }

        private fun wireParams() = listOf("i32") + l.slots

        private fun decodeFrom(call: String, body: MutableList<String>): String {
            val ws = spilled(call, listOf("i32"), l.slots, body)
            return "$exception(${decoder(l)}(${ws.joinToString()})!!)"
        }

        /** `raiseX(e: JsException)`: the exception's `E` through `("tw:err", E)`. */
        fun raise(read: Import): String = made.getOrPut("raise") {
            val flat = flatName("err_${l.path}")
            flatOut.append(flatImport(flat, read, listOf("externref"), listOf("i32"), "")).append('\n')
            val body = mutableListOf<String>()
            val ex = decodeFrom("$flatPkg.$flat(e.thrownValue)", body)
            text.append(block("fun raise$base(e: kotlin.js.JsException): $exception", body + "return $ex", 0)).append('\n')
            "raise$base"
        }

        /** `setX(e: Throwable)`: `e` as an `E` through `("tw:err", "set:E")`. */
        fun set(set: Import): String = made.getOrPut("set") {
            val flat = flatName("err_set_${l.path}")
            flatOut.append(flatImport(flat, set, wireParams(), emptyList(), "")).append('\n')
            val body = listOf("val w = ${encoder(l)}(to$base(e))", "$flatPkg.$flat(${(listOf("w.arm") + l.slots.indices.map { "w.s$it" }).joinToString()})")
            text.append(block("fun set$base(e: kotlin.Throwable)", body, 0)).append('\n')
            "set$base"
        }

        /** `futureErrorX(f)`: a rejected future's `E` through `error<E>`. */
        fun futureError(op: Import): String = made.getOrPut("error") {
            val flat = flatName("error_${l.path}")
            flatOut.append(flatImport(flat, op, listOf("externref"), listOf("i32"), "")).append('\n')
            val body = mutableListOf<String>()
            val ex = decodeFrom("$flatPkg.$flat(f)", body)
            text.append(block("fun futureError$base(f: JsAny): $exception", body + "return $ex", 0)).append('\n')
            "futureError$base"
        }

        /** `rejectX(resolver, e)`: rejects a language-created future through `reject<E>`. */
        fun reject(op: Import): String = made.getOrPut("reject") {
            val flat = flatName("reject_${l.path}")
            flatOut.append(flatImport(flat, op, listOf("externref") + wireParams(), emptyList(), "")).append('\n')
            val body = listOf("val w = ${encoder(l)}(to$base(e))", "$flatPkg.$flat(${(listOf("resolver", "w.arm") + l.slots.indices.map { "w.s$it" }).joinToString()})")
            text.append(block("fun reject$base(resolver: JsAny?, e: kotlin.Throwable)", body, 0)).append('\n')
            "reject$base"
        }
    }

    private val errorTypes = LinkedHashMap<String, Errors>()

    private fun errors(l: EnumL) = errorTypes.getOrPut(l.path) { Errors(l) }

    private val futureOps = HashMap<String, String>()

    /** A flat import of a future operation, once per name. */
    private fun futureOp(imp: Import, params: List<String>, results: List<String>): String = futureOps.getOrPut(imp.name) {
        flatName("future_" + imp.name.replace("<", "_").replace(">", "")).also {
            flatOut.append(flatImport(it, imp, params, results, "")).append('\n')
        }
    }

    private fun paramNames(m: MemberL) = m.params.map { q(sanitize(it.name)) }

    private class Group {
        val methods = StringBuilder()
        val statics = StringBuilder()
    }

    private val groups = LinkedHashMap<String, Group>()
    private class Ns {
        val members = StringBuilder()
        val children = sortedMapOf<String, Ns>()
    }

    private val namespaces = Ns()

    private val topLevel = StringBuilder()

    private fun nsText(path: List<String>) = path.fold(namespaces) { n, seg -> n.children.getOrPut(seg) { Ns() } }.members

    /** The namespaces that are deprecated, by their path in their module. */
    private val deprecatedNs by lazy {
        low.decls.filter { it.kind == "namespace" }.mapNotNull { d -> d.deprecated?.let { d.path.substringAfterLast("\".") to it } }.toMap()
    }

    /**
     * A namespace as an `object`. Every type is declared at the top level, so a
     * namespace there that has a type's name, as an object of constants beside
     * its alias does, would declare it again.
     */
    private fun nsRender(name: String, n: Ns, path: String = name, top: Boolean = false): String {
        val inner = StringBuilder(n.members)
        for ((c, child) in n.children) inner.append(nsRender(c, child, "$path.$c").prependIndent("    ")).append("\n\n")
        val kt = sanitize(name).let { if (top && it in names.values) "${it}_" else it }
        return deprecated("", deprecatedNs[path]) + "object ${q(kt)} {\n${inner.toString().trimEnd()}\n}"
    }

    /** Whether a declaration is written as deprecated: the files that name it then say nothing of their own uses. */
    private var deprecates = false

    /** `@Deprecated` for what states `d`, on `target` of a property: Kotlin wants a message, so one with no note has a fixed one. */
    private fun deprecated(pad: String, d: DeprecatedL?, target: String = ""): String {
        d ?: return ""
        deprecates = true
        return "$pad@${target}Deprecated(${lit(d.note ?: "Deprecated")})\n"
    }

    private fun ind(lines: List<String>, n: Int) = lines.joinToString("") { " ".repeat(n) + it + "\n" }

    /** `fun head {` with `lines` as its body, at indent `n`. */
    private fun block(head: String, lines: List<String>, n: Int) = " ".repeat(n) + "$head {\n" + ind(lines, n + 4) + " ".repeat(n) + "}\n"

    private fun property(head: String, get: List<String>, set: List<String>?, n: Int): String {
        val pad = " ".repeat(n)
        val s = StringBuilder("$pad$head\n").append(block("get()", get, n + 4))
        if (set != null) s.append(block("set(value)", set, n + 4))
        return s.toString()
    }

    /** Each enum's constants, which its companion declares. */
    private val enumConsts = HashMap<String, StringBuilder>()

    /**
     * A constant is a `const val` where a static getter of its name would
     * be: nothing is imported for it, and nothing linked. An enum's is in
     * the enum's companion, as a `const val` is no extension.
     */
    private fun constant(c: ConstL) {
        val owner = c.owner?.let { classes[it] }
        val ofEnum = c.owner?.takeIf { owner == null }?.let { enums[it] ?: unsupported("no declaration of `$it`") }
        val top = c.owner == null && c.namespace.isEmpty()
        // A property of a type's name is a redeclaration, and of an arm's hides the arm.
        val taken = when {
            top -> names.values
            ofEnum != null -> ofEnum.arms.map { armKt(ofEnum, it) } + "entries"
            else -> emptyList()
        }
        val name = sanitize(c.name).let { n -> q(if (n in taken) "${n}_" else n) }
        if (!declared.add("${c.owner ?: c.namespace.joinToString(".")}|true|get|$name()")) unsupported("a duplicate Kotlin declaration of `$name`")
        val n = if (top) 0 else if (ofEnum != null) 8 else 4
        val pad = " ".repeat(n)
        val text = kdoc(pad, c.doc) + deprecated(pad, c.deprecated) + pad + "const val $name: ${scalarKt(c.type)} = ${constLit(c.type, c.value)}\n"
        when {
            ofEnum != null -> enumConsts.getOrPut(ofEnum.path) { StringBuilder() }.append(text)
            owner != null -> groups.getOrPut(owner.path) { Group() }.statics.append(text).append('\n')
            top -> topLevel.append(text).append('\n')
            else -> nsText(c.namespace).append(text).append('\n')
        }
    }

    private fun importMember(m: MemberL) {
        if (m.kind == "set" && m.key in usedSetters) return
        val sig = m.sig ?: unsupported(m.error ?: "no layout")
        tmp = 0
        val fname = flatName(m.key)
        val flat = flatImport(fname, Import(m.module!!, m.key), sig.coreParams, sig.coreResults, kdoc("", m.doc))
        val owner = m.owner?.let { classes[it] }
        // An enum's static member extends the enum's companion.
        val ofEnum = m.owner?.takeIf { owner == null }?.let { enums[it] ?: libEnums[it] }
        val recv = ofEnum?.let { "${enumKt(it)}.Companion." } ?: ""
        val names = paramNames(m)
        val ps = m.params.indices.map { i -> sig.params.first { it.role == "param" && it.index == i }.repr!! }
        // A rest parameter is a vararg of its elements.
        val rest = ps.lastOrNull()?.takeIf { m.params.last().rest && it.kind == "array" && !it.nullable }
        val restElem = rest?.let { projected { elem(it.elem)?.kt ?: jsElem(it.elem) } }?.takeIf { it !in unsignedKt }
        fun decl(i: Int, type: String) = if (restElem != null && i == names.lastIndex) "vararg ${names[i]}: $restElem" else "${names[i]}: $type"
        val psDecl = names.indices.joinToString { i -> decl(i, projected { kt(ps[i]) }) }
        val args = names.indices.associateWith { i ->
            if (restElem == null || i != names.lastIndex) names[i]
            else names[i] + if (elem(rest!!.elem) != null) ".toList()" else ".toList().toJsArray()"
        }
        val res = sig.results.firstOrNull()?.repr
        val ctorType = if (m.kind == "new" && owner != null) ownerType(owner) else null
        val resKt = ctorType?.let { ": $it" } ?: res?.let { ": ${kt(it)}" } ?: ""
        // A type parameter of the member's that its signature doesn't name can't be inferred, and is dropped.
        val mt = m.tparams.map { it.name }.filter { Regex("\\b${Regex.escape(sanitize(it))}\\b").containsMatchIn(psDecl + resKt) }
        val tps = owner?.tparams.orEmpty().map { it.name } + mt
        val mtps = tparamDecl(mt)
        val static = owner == null || m.isStatic || m.kind == "new"
        val scope = m.namespace.joinToString(".")
        fun sigKey(n: String, types: List<String> = ps.map { projected { kt(it) } }) = "${owner?.path ?: ofEnum?.path ?: scope}|$static|${m.kind}|$n(${types.joinToString()})"
        val name = q(sanitize(m.name ?: "new")).let { n ->
            // An overload Kotlin's types don't tell apart from another is named by the IR types it
            // differs from that one in, or by whether it takes a rest parameter.
            val mine = ps.mapIndexed { i, p -> p.ty to m.params[i].rest }
            val other = claimed.getOrPut(sigKey(n)) { mine }
            val words = mine.indices.joinToString("") { i ->
                when {
                    other[i] == mine[i] -> ""
                    other[i].first == mine[i].first -> if (mine[i].second) "Rest" else "List"
                    else -> typeWord(mine[i].first)
                }
            }
            val variant = q(sanitize(sanitize(m.name ?: "new") + "With" + words))
                .takeIf { words.isNotEmpty() && (m.kind == "method" || m.kind == "new") }
            when {
                declared.add(sigKey(n)) -> n
                variant != null && declared.add(sigKey(variant)) -> variant
                else -> unsupported("a duplicate Kotlin declaration of `$n`")
            }
        }
        fun body(receiver: String) = importBody(m, sig, fname, args, receiver, ctorType)
        // A `var`'s accessors are each deprecated as their own member is.
        fun doc(n: Int, setter: MemberL? = null) = " ".repeat(n).let { pad ->
            kdoc(pad, m.doc) + when (setter) {
                null -> deprecated(pad, m.deprecated)
                else -> deprecated(pad, m.deprecated, "get:") + deprecated(pad, setter.deprecated, "set:")
            }
        }
        // A payload enum parameter also takes each single-payload arm's value
        // directly, and a future parameter a suspend block to run.
        fun overloads(head: String, callee: String, targs: List<String>, n: Int): String {
            val types = ps.map { projected { kt(it) } }
            val call = callee + if (targs.isEmpty()) "" else "<${targs.joinToString { sanitize(it) }}>"
            val out = StringBuilder()
            ps.forEachIndexed { i, r ->
                if (isFuture(r)) {
                    val v = kt(r.value)
                    eraseToAny = true
                    val closed = try { kt(r.value) == v } finally { eraseToAny = false }
                    val ts = types.toMutableList().also { it[i] = "suspend () -> $v" }
                    if (closed && declared.add(sigKey(name, ts))) {
                        val decl = names.indices.joinToString { j -> decl(j, ts[j]) }
                        val args = names.mapIndexed { j, pn -> if (j == i) "${futureFactory(r)}($pn)" else if (restElem != null && j == names.lastIndex) "*$pn" else pn }
                        out.append(deprecated(" ".repeat(n), m.deprecated)).append(" ".repeat(n)).append("fun $head($decl)$resKt = $call(${args.joinToString()})\n")
                    }
                }
                fun payloadEnum(r: Repr) = r.kind == "enum" && r.enum.shape == "payload" && r.enum.origin == "decl"
                if (!payloadEnum(r)) return@forEachIndexed
                // An arm that is an enum also takes each of its own arms' values.
                fun arms(r: Repr, type: String, wrap: (String) -> String, depth: Int) {
                    for (a in r.enum.arms) {
                        val p = a.payload.singleOrNull()?.takeIf { it.kind != "erased" } ?: continue
                        val arm = heldArm(r.enum, a) ?: a
                        val held = arm.payload.singleOrNull() ?: p
                        val t = try { projected { kt(p).takeIf { passes(held, p) } } } catch (e: Unsupported) { null } ?: continue
                        val wrapped = { pn: String -> wrap("${type.removeSuffix("?")}.${armKt(r.enum, arm)}($pn)") }
                        val ts = types.toMutableList().also { it[i] = t }
                        if (t != "JsAny?" && declared.add(sigKey(name, ts))) {
                            val decl = names.indices.joinToString { j -> decl(j, ts[j]) }
                            val args = names.mapIndexed { j, pn -> if (j == i) wrapped(pn) else if (restElem != null && j == names.lastIndex) "*$pn" else pn }
                            out.append(deprecated(" ".repeat(n), m.deprecated)).append(" ".repeat(n)).append("fun $head($decl)$resKt = $call(${args.joinToString()})\n")
                        }
                        if (payloadEnum(p) && depth < 4) arms(p, t, wrapped, depth + 1)
                    }
                }
                arms(r, types[i], { it }, 0)
            }
            return if (out.isEmpty()) "" else "$out\n"
        }
        when {
            ofEnum != null && m.kind == "get" ->
                topLevel.append(doc(0)).append(property("val $recv$name$resKt", body(""), null, 0)).append('\n')
            ofEnum != null && m.kind == "set" -> {
                val setName = "set${upperFirst(sanitize(m.name!!))}"
                topLevel.append(doc(0)).append(block("fun $recv$setName($psDecl)", body(""), 0)).append('\n')
                    .append(overloads("$recv$setName", setName, emptyList(), 0))
            }
            ofEnum != null ->
                topLevel.append(doc(0)).append(block("fun $mtps$recv$name($psDecl)$resKt", body(""), 0)).append('\n')
                    .append(overloads("$mtps$recv$name", name, mt, 0))
            owner == null && (m.kind == "get" || m.kind == "set") -> {
                val out = if (m.namespace.isEmpty()) topLevel else nsText(m.namespace)
                val n = if (m.namespace.isEmpty()) 0 else 4
                val clash = m.namespace.isEmpty() && this.names.values.contains(sanitize(m.name!!))
                if (m.kind == "set") {
                    val setName = "set${upperFirst(sanitize(m.name!!))}"
                    out.append(doc(n)).append(block("fun $setName($psDecl)", body(""), n)).append('\n')
                    out.append(overloads(setName, setName, emptyList(), n))
                } else {
                    val getBody = body("")
                    val set = if (clash) null else foldedSetter(scope to m.name, res, "")
                    when {
                        clash -> out.append(doc(n)).append(block("fun get${upperFirst(sanitize(m.name))}()$resKt", getBody, n))
                        set != null -> out.append(doc(n, set.first)).append(property("var $name$resKt", getBody, set.second, n))
                        else -> out.append(doc(n)).append(property("val $name$resKt", getBody, null, n))
                    }
                    out.append('\n')
                }
            }
            owner == null && m.namespace.isEmpty() ->
                topLevel.append(doc(0)).append(block("fun $mtps$name($psDecl)$resKt", body(""), 0)).append('\n')
                    .append(overloads("$mtps$name", name, mt, 0))
            owner == null ->
                nsText(m.namespace).append(doc(4)).append(block("fun $mtps$name($psDecl)$resKt", body(""), 4)).append('\n')
                    .append(overloads("$mtps$name", name, mt, 4))
            m.kind == "new" && m.name == null -> {
                val t = typeName(owner.path)
                topLevel.append(doc(0)).append(block("fun ${tparamDecl(tps)}$t($psDecl)$resKt", body(""), 0)).append('\n')
                    .append(overloads("${tparamDecl(tps)}$t", t, tps, 0))
            }
            m.isStatic || m.kind == "new" -> {
                val g = groups.getOrPut(owner.path) { Group() }
                g.statics.append(doc(4)).append(
                    when (m.kind) {
                        "get" -> property("val $name$resKt", body(""), null, 4)
                        "set" -> block("fun set${upperFirst(sanitize(m.name!!))}($psDecl)", body(""), 4) +
                            overloads("set${upperFirst(sanitize(m.name))}", "set${upperFirst(sanitize(m.name))}", emptyList(), 4)
                        "new" -> block("fun ${tparamDecl(tps)}$name($psDecl)$resKt", body(""), 4) + overloads("${tparamDecl(tps)}$name", name, tps, 4)
                        else -> block("fun $mtps$name($psDecl)$resKt", body(""), 4) + overloads("$mtps$name", name, mt, 4)
                    },
                ).append('\n')
            }
            else -> {
                val g = groups.getOrPut(owner.path) { Group() }
                val recv = ownerType(owner)
                val all = tparamDecl(tps)
                when (m.kind) {
                    "get" -> {
                        val getBody = body("this")
                        val set = foldedSetter(owner.path to m.name, res, "this")
                        val head = (if (set != null) "var " else "val ") + "$all$recv.$name$resKt"
                        g.methods.append(doc(0, set?.first)).append(property(head, getBody, set?.second, 0)).append('\n')
                    }
                    "set" -> {
                        val setName = "set${upperFirst(sanitize(m.name!!))}"
                        g.methods.append(doc(0)).append(block("fun $all$recv.$setName($psDecl)", body("this"), 0)).append('\n')
                            .append(overloads("$all$recv.$setName", setName, tps, 0))
                    }
                    else -> g.methods.append(doc(0)).append(block("fun $all$recv.$name($psDecl)$resKt", body("this"), 0)).append('\n')
                        .append(overloads("$all$recv.$name", name, tps, 0))
                }
            }
        }
        flatOut.append(flat).append('\n')
    }

    /**
     * The setter that folds into a getter's `var`, and its body: the first
     * one in `scope` taking the getter's type `res`. Its member is then
     * passed over.
     */
    private fun foldedSetter(scope: Pair<String, String?>, res: Repr?, receiver: String): Pair<MemberL, List<String>>? {
        val setter = pendingSetters[scope]?.takeIf { s ->
            s.sig?.params?.firstOrNull { it.role == "param" }?.repr?.let { kt(it) } == res?.let { kt(it) }
        } ?: return null
        val sig = setter.sig!!
        val fname = flatName(setter.key)
        val flat = flatImport(fname, Import(setter.module!!, setter.key), sig.coreParams, sig.coreResults, kdoc("", setter.doc))
        val body = importBody(setter, sig, fname, mapOf(0 to "value"), receiver)
        usedSetters += setter.key
        flatOut.append(flat).append('\n')
        return setter to body
    }

    private val pendingSetters = HashMap<Pair<String, String?>, MemberL>()
    private val declared = HashSet<String>()
    /** The IR type of each parameter, and whether it is a rest parameter, of the member that has each Kotlin signature. */
    private val claimed = HashMap<String, List<Pair<String, Boolean>>>()
    private val usedSetters = HashSet<String>()

    private fun exportMember(m: MemberL) {
        val sig = m.sig ?: unsupported(m.error ?: "no layout")
        tmp = 0
        val owner = m.owner?.let { classes[it] }
        val wires = mutableListOf<String>()
        val args = mutableListOf<String>()
        var handle: String? = null
        var w = 0
        for (p in sig.params) {
            val ws = p.wire.map { "p${w++}" }
            wires += p.wire
            when (p.role) {
                "this" -> {}
                "handle" -> handle = fromWire(p.repr!!, ws)
                "param" -> args += fromWire(p.repr!!, ws)
                else -> unsupported("an export position `${p.role}`")
            }
        }
        val params = sig.params.flatMap { it.wire }.mapIndexed { i, t -> "p$i: ${wireKt(t)}" }
        val name = sanitize(m.name ?: "new")
        val call = when {
            owner == null -> {
                val ofEnum = m.owner?.let { sanitize(it.substringAfterLast('.')) }
                val fn = (m.namespace.filter { it != "default" } + listOfNotNull(ofEnum) + name).joinToString("_")
                appFn(fn, m, sig)
                "$appPkg.${q(fn)}(${args.joinToString()})"
            }
            m.kind == "new" -> {
                appClassMember(owner, m, sig)
                "${appClass(owner.path)}(${args.joinToString()})"
            }
            m.isStatic -> {
                appClassMember(owner, m, sig)
                "${appClass(owner.path)}.${q(name)}(${args.joinToString()})"
            }
            else -> {
                val folded = m.kind == "set" && foldsExportSetter(owner, m, sig)
                appClassMember(owner, m, sig, folded)
                val self = handle ?: unsupported("an instance export without a handle")
                when {
                    m.kind == "get" -> "$self.${q(name)}"
                    folded -> "$self.${q(name)} = ${args[0]}"
                    m.kind == "set" -> "$self.${q("set" + upperFirst(name))}(${args.joinToString()})"
                    else -> "$self.${q(name)}(${args.joinToString()})"
                }
            }
        }
        val res = sig.results.firstOrNull()
        val resKt = sig.coreResults.firstOrNull()?.let { ": ${wireKt(it)}" } ?: ""
        val future = res?.repr?.takeIf { it.kind == "host" && it.of == "future" }
        val body = when {
            res == null -> listOf(call)
            future != null -> {
                if (future.nullable) unsupported("a nullable future export result")
                futureExport(future, call)
            }
            else -> {
                val c = toWire(res.repr!!, "r")
                listOf("val r = $call") + c.pre + returned(c.exprs, sig.coreResults, sig.coreSpill)
            }
        }.let { b ->
            val t = sig.throws ?: return@let b
            val set = errors(t.enum).set(t.set)
            listOf("try {") + b.map { "    $it" } + "} catch (e: kotlin.Throwable) {" +
                ("    $set(e)") + listOfNotNull(sig.coreResults.firstOrNull()?.let { "    return ${zero(it)}" }) + "}"
        }
        val fname = flatName("export_${m.key}")
        exportOut.append(kdoc("", m.doc))
            .append("${exportAnn(m.key, wires + sig.coreResults)}\nfun $fname(${params.joinToString()})$resKt {\n")
            .append(body.joinToString("") { "    $it\n" }).append("}\n\n")
        if (owner != null) m.construct?.let { construct(owner, m, it) }
    }

    /**
     * `new<Class>(...)`: constructs an exported class with an imported base
     * through JS (`tw:new`), which runs its JS constructor and re-enters the
     * constructor export, and recovers the instance with `tw:unbox`. A
     * base-less class is constructed natively and wrapped on crossing.
     */
    private fun construct(owner: DeclL, m: MemberL, sig: Sig) {
        tmp = 0
        val fname = flatName("new_${m.key}")
        flatOut.append(flatImport(fname, Import("tw:new", m.key), sig.coreParams, sig.coreResults, "")).append('\n')
        val unbox = boxImport(owner.unbox ?: BoxOp(Import("tw:unbox", owner.path), listOf("externref"), listOf("externref"), emptyList()))
        val names = paramNames(m)
        val args = names.indices.associateWith { names[it] }
        val app = appClass(owner.path)
        val b = importBody(m, sig, fname, args, "", "JsAny")
        val body = b.dropLast(1) + "return $unbox(${b.last().removePrefix("return ")})!!.unsafeCast<JsReference<$app>>().get()"
        val psDecl = m.params.indices.joinToString { i ->
            "${names[i]}: ${kt(sig.params.first { it.role == "param" && it.index == i }.repr!!)}"
        }
        val variant = m.name?.let { upperFirst(sanitize(it)) } ?: ""
        exportOut.append("/** A new `${typeName(owner.path)}` constructed through JS. */\n")
            .append(block("fun new${typeName(owner.path)}$variant($psDecl): $app", body, 0)).append("\n")
    }

    private fun appParams(m: MemberL, sig: Sig) = m.params.indices.joinToString { i ->
        "${q(sanitize(m.params[i].name))}: ${kt(sig.params.first { it.role == "param" && it.index == i }.repr!!)}"
    }

    /** A type's spelling as a word of a name: a view and a copy by what they are. */
    private fun typeWord(ty: String) = when {
        ty.startsWith("*") -> "View"
        ty.endsWith("[]") -> "Vec"
        else -> Regex("[A-Za-z0-9]+").findAll(ty).joinToString("") { upperFirst(it.value) }
    }

    /** The aliases Kotlin declares as a `typealias`: those without type parameters that don't recur. */
    private val typeAliases: Map<String, String> by lazy {
        val out = LinkedHashMap<String, String>()
        for (d in low.decls) {
            if (d.kind != "alias" || d.recursive || d.repr == null) continue
            runCatching { kt(d.repr) }.onSuccess { if (it != typeName(d.path)) out[d.path] = it }
        }
        out
    }

    private fun aliasText(): String {
        val out = StringBuilder()
        val decls = low.decls.filter { it.kind == "alias" }.associateBy { it.path }
        for ((path, t) in typeAliases) out.append(deprecated("", decls[path]?.deprecated)).append("typealias ${typeName(path)} = $t\n\n")
        var i = 0
        while (i < funInterfaces.size) {
            val rec = funInterfaces.values.elementAt(i++)
            val f = rec.toLang
            val ps = f.fnParams.mapIndexed { j, p -> "a$j: ${kt(p)}" }
            out.append("/** `${rec.ty}`, which names itself. */\nfun interface ${sanitize(rec.name)} {\n")
                .append("    operator fun invoke(${ps.joinToString()}): ${kt(f.fnResult)}\n}\n\n")
        }
        return out.toString()
    }

    private fun appResult(sig: Sig) = sig.results.firstOrNull()?.repr?.let { r ->
        if (r.kind == "host" && r.of == "future") ": ${kt(r.value)}" else ": ${kt(r)}"
    } ?: ""

    /** An export returning a future is a `suspend` function, run as a task. */
    private fun appSuspend(sig: Sig) =
        if (sig.results.firstOrNull()?.repr?.let { it.kind == "host" && it.of == "future" } == true) "suspend " else ""

    private fun appBody(sig: Sig, what: String) =
        appResult(sig).let { if (it.isEmpty()) " { TODO(${lit(what)}) }" else "$it = TODO(${lit(what)})" }

    private fun appFn(fn: String, m: MemberL, sig: Sig) {
        appOut.append("${appSuspend(sig)}fun ${q(fn)}(${appParams(m, sig)})${appBody(sig, fn)}\n\n")
    }

    /**
     * An export setter folds into its getter's `var` when it takes the
     * getter's type; the first such setter wins, and the rest are `setX` funs.
     */
    private fun foldsExportSetter(owner: DeclL, m: MemberL, sig: Sig): Boolean {
        val value = sig.params.filter { it.role == "param" }.singleOrNull()?.repr ?: return false
        val getter = low.members.firstOrNull {
            !it.import && it.owner == m.owner && it.kind == "get" && !it.isStatic && it.name == m.name
        }?.sig?.results?.singleOrNull()?.repr ?: return false
        return kt(getter) == kt(value) && foldedExportSetters.add(owner.path to m.name)
    }

    /** A struct's `data class`: each field's Kotlin name and type, in the order its tuple lays them out. */
    private class StructK(val fields: List<String>, val types: List<String>)

    /** Each struct's `data class`, or why it has none. */
    private val structKs = HashMap<String, Pair<StructK?, String?>>()

    /** Types as a declaration of the package's top level writes them. */
    private fun <R> declared(f: () -> R): R {
        val outer = qual
        qual = ""
        try {
            return projected(false, f)
        } finally {
            qual = outer
        }
    }

    /**
     * A struct (IR.md §4) as the `data class` of its fields. It crosses
     * as its tuple does, so one with no class is bound as that tuple:
     * where a field has no Kotlin type, or two have one Kotlin name.
     */
    private fun structK(path: String): Pair<StructK?, String?> = structKs.getOrPut(path) {
        val r = structs[path]?.repr ?: return@getOrPut null to "no layout here"
        val fields = r.m.strs("fields").map { sanitize(it) }
        if (fields.distinct().size != fields.size) return@getOrPut null to "two fields have one Kotlin name"
        try {
            StructK(fields, declared { r.elems.map { kt(it) } }) to null
        } catch (e: Unsupported) {
            null to e.message
        }
    }

    /**
     * The `data class` of a struct's layout. A position whose fields
     * have other Kotlin types than JS gives, as one that passes a
     * `suspend` function does, takes the tuple instead.
     */
    private fun structOf(r: Repr): StructK? {
        if (r.kind != "tuple" || r.m["fields"] == null) return null
        val k = structK(r.bare).first ?: return null
        return k.takeIf { it.types == declared { r.elems.map { e -> kt(e) } } }
    }

    private fun structText(): String {
        val out = StringBuilder()
        for (d in low.decls) {
            if (d.kind != "struct") continue
            val (k, why) = structK(d.path)
            if (k == null) {
                warnings += "struct ${d.path}: bound as its tuple: $why"
                continue
            }
            val fields = d.raw.list("fields").map { it.obj("field") }
            val props = k.fields.indices.map { i ->
                kdoc("    ", fields[i].strOrNull("doc")) + deprecated("    ", DeprecatedL.of(fields[i])) +
                    "    val ${q(k.fields[i])}: ${k.types[i]},\n"
            }
            out.append(kdoc("", d.doc)).append(deprecated("", d.deprecated))
            out.append("data class ${typeName(d.path)}(\n${props.joinToString("")})\n\n")
        }
        return out.toString()
    }

    /** Arities of the generated `TupleN` classes: Kotlin has only `Pair` and `Triple`. */
    private val tuples = sortedSetOf<Int>()

    private val ordinals = listOf("first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth")

    private fun tupleField(i: Int) = ordinals.getOrElse(i) { "v$it" }

    private fun tupleClass(n: Int) = when (n) {
        2 -> "Pair"
        3 -> "Triple"
        else -> "Tuple$n".also { tuples += n }
    }

    /** A `T[]` as Kotlin's array of its element; the unsigned elements share the signed arrays, bit for bit. */
    private fun vecKt(elem: String) = when (elem) {
        "i8", "u8" -> "ByteArray"
        "i16", "u16" -> "ShortArray"
        "i32", "u32" -> "IntArray"
        "i64", "u64" -> "LongArray"
        "f16", "f32" -> "FloatArray"
        "f64" -> "DoubleArray"
        else -> unsupported("a typed array of $elem")
    }

    /** The JS typed array class of a `T[]`. */
    private fun typedArray(elem: String) = when (elem) {
        "i8" -> "Int8Array"
        "u8" -> "Uint8Array"
        "i16" -> "Int16Array"
        "u16" -> "Uint16Array"
        "i32" -> "Int32Array"
        "u32" -> "Uint32Array"
        "i64" -> "BigInt64Array"
        "u64" -> "BigUint64Array"
        "f16" -> "Float16Array"
        "f32" -> "Float32Array"
        "f64" -> "Float64Array"
        else -> unsupported("a typed array of $elem")
    }

    private val foldedExportSetters = HashSet<Pair<String, String?>>()

    private fun appClassMember(owner: DeclL, m: MemberL, sig: Sig, folded: Boolean = false) {
        val list = appClasses.getOrPut(owner.path) { mutableListOf() }
        val name = q(sanitize(m.name ?: "new"))
        list += when {
            m.kind == "new" -> "new(${appParams(m, sig)})"
            m.isStatic -> "static ${appSuspend(sig)}fun $name(${appParams(m, sig)})${appBody(sig, m.name ?: "")}"
            m.kind == "get" -> "val $name${appResult(sig)} get() = TODO(${lit(m.name!!)})"
            m.kind == "set" && folded -> "set $name"
            m.kind == "set" -> "fun ${q("set" + upperFirst(sanitize(m.name!!)))}(${appParams(m, sig)}) { TODO(${lit(m.name)}) }"
            else -> "${appSuspend(sig)}fun $name(${appParams(m, sig)})${appBody(sig, m.name!!)}"
        }
    }

    private fun trampoline(ty: String, r: Repr): String {
        tmp = 0
        eraseToAny = true
        try {
            return trampolineText(ty, r)
        } finally {
            eraseToAny = false
        }
    }

    private fun trampolineText(ty: String, r: Repr): String {
        val op = r.op ?: unsupported("no trampoline signature for `$ty`")
        val rec = recOf(r)
        val fnType = rec?.let { funInterface(it) } ?: fnKt(r)
        var w = 1
        val args = r.fnParams.map { p -> fromWire(p, p.wire.map { "p${w++}" }) }
        val params = op.coreParams.mapIndexed { i, t -> "p$i: ${wireKt(t)}" }
        val call = "f(${args.joinToString()})"
        val res = r.fnResult
        val body = mutableListOf("val f = p0!!.unsafeCast<JsReference<$fnType>>().get()")
        if (rec == null && isFuture(res)) body += futureExport(res, call)
        else if (res.kind == "unit" || res.kind == "never") body += call else {
            val c = toWire(res, "r")
            body += "val r = $call"
            body += c.pre
            body += returned(c.exprs, op.coreResults, op.coreSpill)
        }
        val resKt = op.coreResults.firstOrNull()?.let { ": ${wireKt(it)}" } ?: ""
        return "${exportAnn(r.trampoline, op.coreParams + op.coreResults)}\nfun ${flatName("trampoline_$ty")}(${params.joinToString()})$resKt {\n" +
            body.joinToString("") { "    $it\n" } + "}\n\n"
    }

    private fun encoder(l: EnumL) = codec("encode", l)
    private fun decoder(l: EnumL) = codec("decode", l)

    private fun codec(op: String, l: EnumL) = libNames[l.path]?.let {
        it.substringBeforeLast('.') + ".$op" + sanitize(it.substringAfterLast('.'))
    } ?: "$op${sanitize(enumIdent(l))}"

    private fun enumIdent(l: EnumL) = when (l.origin) {
        "err" -> "Err"
        "nested" -> "Nested_" + sanitize(l.path)
        else -> typeName(l.path)
    }

    private fun enumText(l: EnumL): String {
        // Lazy, as a `T?!` is named each way by that way's layout.
        val name by lazy { enumKt(l) }
        val out = StringBuilder()
        val consts = enumConsts[l.path] ?: ""
        val slots = l.slots
        val wireClass = "${sanitize(enumIdent(l))}Wire"
        // An arm of a base is the base's, and deprecated there.
        val own = declOf(l)
        val arms = own?.deprecatedArms.orEmpty()
        fun wireDecls() = (listOf("val arm: Int") + slots.mapIndexed { i, t -> "val s$i: ${wireKt(t)}" }).joinToString()
        fun zeros() = slots.map { zero(it) }
        // Lazy, as a `boxed` with no layout is [Unsupported]: each arm's encoder says so.
        val given by lazy { toJs(l) }
        fun armWire(arm: ArmL, values: List<String>): String {
            val a = given.arms.first { it.index == arm.index }
            val convs = a.payload.zip(values).map { (p, v) -> toWire(p, v) }
            val exprs = convs.flatMap { it.exprs }
            val s = zeros().toMutableList()
            a.slots.forEachIndexed { j, slot -> s[slot] = exprs[j] }
            val pre = convs.flatMap { it.pre }
            val ctor = "$wireClass(${(listOf(a.index.toString()) + s).joinToString()})"
            return if (pre.isEmpty()) ctor else "{ ${pre.joinToString("; ")}; $ctor }"
        }
        fun armRead(a: ArmL): List<String> {
            var i = 0
            return a.payload.map { p ->
                val ws = (0 until p.wire.size).map { "s${a.slots[i++]}" }
                fromWire(p, ws)
            }
        }
        // What Kotlin gives for each of an arm's payloads; none where the enum isn't passed to JS.
        fun givenArm(a: ArmL): List<Repr>? = try { given.arms.first { it.index == a.index }.payload } catch (e: Unsupported) { null }
        when {
            l.origin == "nested" -> {
                fun value(e: EnumL) = e.arms.first { it.name == "Value" }
                if (nestedNamed(l, true) && nestedWritten.add(l.path to true)) {
                    // Kotlin's one null is written as the value's none, `undefined`, as a `T?` writes it.
                    val w = armWire(value(given), listOf("v")).let { if (it.startsWith("{")) "run $it" else it }
                    out.append("class $wireClass(${wireDecls()})\n\n")
                    out.append("fun ${encoder(l)}(v: ${enumKt(given)}): $wireClass =\n    $w\n\n")
                }
                if (nestedNamed(l, false) && nestedWritten.add(l.path to false)) {
                    val from = fromJs(l)
                    val n = from.arms.first { it.name == "Null" }
                    out.append("fun ${decoder(l)}(${wireDecls().replace("val ", "")}): ${enumKt(from)} = when (arm) {\n    ${n.index} -> null\n    else -> ${armRead(value(from))[0]}\n}\n\n")
                }
            }
            l.shape == "index" -> {
                out.append(deprecated("", own?.deprecated)).append("enum class $name(val index: Int) {\n")
                out.append(l.arms.joinToString(",\n") { deprecated("    ", arms[it.name]) + "    ${armKt(l, it)}(${it.index})" }).append(";\n\n")
                out.append("    companion object {\n$consts        fun fromIndex(index: Int): $name = entries.first { it.index == index }\n    }\n}\n\n")
            }
            l.shape == "carrier" -> {
                val c = l.carrierScalar!!
                out.append(deprecated("", own?.deprecated)).append("value class $name(val value: ${scalarKt(c)}) {\n    companion object {\n")
                for (a in l.arms) out.append(deprecated("        ", arms[a.name])).append("        val ${armKt(l, a)} = $name(${sLit(c, a.index)})\n")
                out.append(consts).append("    }\n}\n\n")
            }
            else -> {
                out.append(deprecated("", own?.deprecated)).append("sealed interface $name {\n")
                if (consts.isNotEmpty()) out.append("    companion object {\n$consts    }\n")
                else if (l.path in staticEnums) out.append("    companion object\n")
                // An arm of the type's own name hides it in its body.
                val base = if (l.arms.any { armKt(l, it) == name }) "$pkg.$name" else name
                for (a in l.arms) {
                    val an = armKt(l, a)
                    out.append(deprecated("    ", arms[a.name]))
                    if (a.payload.isEmpty()) out.append("    data object $an : $base\n")
                    else {
                        qual = "$pkg."
                        val to = givenArm(a)
                        val fields = try {
                            // An arm is passed to JS, and made from what JS returns.
                            projected {
                                a.payload.mapIndexed { i, p ->
                                    val t = if (to != null && suspends(p, to[i])) kt(to[i]) else kt(p)
                                    "val ${if (a.payload.size == 1) "value" else "v$i"}: $t"
                                }
                            }
                        } finally {
                            qual = ""
                        }
                        out.append("    data class $an(${fields.joinToString()}) : $base\n")
                    }
                }
                out.append("}\n\n")
                out.append("class $wireClass(${wireDecls()})\n\n")
                out.append("fun ${encoder(l)}(v: $name?): $wireClass = when (v) {\n")
                out.append("    null -> $wireClass(${(listOf("0") + zeros()).joinToString()})\n")
                for (a in l.arms) {
                    val an = "$name.${armKt(l, a)}"
                    val vs = a.payload.indices.map { if (a.payload.size == 1) "v.value" else "v.v$it" }
                    val w = try {
                        // The arm holds its values as JS gives them, so one Kotlin gives as another type can't be passed.
                        for ((held, to) in a.payload.zip(given.arms.first { it.index == a.index }.payload)) {
                            if (!passes(held, to)) unsupported("`${held.ty}` is `${kt(held)}` from JS, and `${kt(to)}` from Kotlin")
                        }
                        armWire(a, vs)
                    } catch (e: Unsupported) {
                        "throw UnsupportedOperationException(${lit(e.message ?: "")})"
                    }
                    out.append("    ${if (a.payload.isEmpty()) "" else "is "}$an -> $w\n")
                }
                out.append("}\n\n")
                out.append("fun ${decoder(l)}(${wireDecls().replace("val ", "")}): $name? = when (arm) {\n    0 -> null\n")
                for (a in l.arms) {
                    val an = "$name.${armKt(l, a)}"
                    val to = givenArm(a)
                    val pre = mutableListOf<String>()
                    val reads = armRead(a).mapIndexed { i, e ->
                        if (to == null || !suspends(a.payload[i], to[i])) e
                        else fresh("g").let { g -> pre += "val $g = $e"; suspending(a.payload[i], g) }
                    }
                    val read = if (a.payload.isEmpty()) an else "$an(${reads.joinToString()})"
                    out.append("    ${a.index} -> ${if (pre.isEmpty()) read else "{ ${pre.joinToString("; ")}; $read }"}\n")
                }
                out.append("    else -> throw IllegalStateException(\"${name}: arm \$arm\")\n}\n\n")
            }
        }
        return out.toString()
    }

    /**
     * `C.toJs()` and `JsAny.toC()`: an exported class's instance as its box,
     * the JS wrapper an erased position holds, and back (§13).
     */
    private fun classBox(d: DeclL): String {
        val (box, unbox) = handleOps(d.box, d.unbox) ?: return ""
        if (d.tparams.isNotEmpty()) return ""
        val app = appClass(d.path)
        val name = typeName(d.path)
        return "/** `$name` as its box: the JS wrapper an erased position holds. */\n" +
            "fun $app.toJs(): JsAny = $box(this.toJsReference())!!\n\n" +
            "/** The `$name` a box holds; a `JsException` unless it's a live `$name` wrapper. */\n" +
            "fun JsAny.to$name(): $app = $unbox(this)!!.unsafeCast<JsReference<$app>>().get()\n\n"
    }

    /** `F.toJs()` and `JsAny.toFn…()` for a function type the language provides. */
    private fun callbackBox(r: Repr): String {
        val (box, unbox) = handleOps(r.box, r.unbox) ?: return ""
        tmp = 0
        eraseToAny = true
        try {
            val ps = r.fnParams.map { kt(it) }
            val rec = recOf(r)
            val suspends = rec == null && isFuture(r.fnResult)
            val res = kt(if (suspends) r.fnResult.value else r.fnResult)
            val fnType = rec?.let { funInterface(it) } ?: fnKt(r)
            val name = (if (suspends) "SuspendFn" else "Fn") + ps.joinToString("") { ktIdent(it) } + "To" + ktIdent(res)
            if (!boxHelpers.add(name)) return ""
            return "/** A `${r.fnName}` as its box: a JS function calling it. */\n" +
                "fun ($fnType).toJs(): JsAny = $box(this.toJsReference())!!\n\n" +
                "/** The function a box holds; a `JsException` unless it's one this module provided. */\n" +
                "fun JsAny.to$name(): $fnType = $unbox(this)!!.unsafeCast<JsReference<$fnType>>().get()\n\n"
        } finally {
            eraseToAny = false
        }
    }

    /** `E.toJs()` and `JsAny.toE()`: an enum as its box, its arm's JS value, and back. */
    private fun enumBox(d: DeclL): String {
        val box = d.box ?: return ""
        val unbox = d.unbox ?: return ""
        val l = d.enum ?: return ""
        fun repr(layout: Map<String, Any?>) = Repr(l.path, box.params, "enum", false, mapOf("enum" to layout))
        tmp = 0
        val k = enumKt(l)
        val name = typeName(l.path)
        val c = toWire(repr(d.boxed), "this")
        val pre = mutableListOf<String>()
        val ws = spilled("${boxImport(unbox)}(this)", unbox.results, unbox.spill, pre)
        val v = fromWire(repr(d.raw.obj("layout")), ws)
        return "/** `$name` as its box: its arm's JS value. */\n" +
            block("fun $k.toJs(): JsAny", c.pre + "return ${boxImport(box)}(${c.exprs.joinToString()})!!", 0) + "\n" +
            "/** The `$name` a box holds; a `JsException` unless it's one of its arms. */\n" +
            block("fun JsAny.to$name(): $k", pre + "return $v", 0) + "\n"
    }

    /** A handle's box ops, which take and give one `externref` under host handles. */
    private fun handleOps(box: BoxOp?, unbox: BoxOp?): Pair<String, String>? {
        if (box == null || unbox == null) return null
        if (box.params != listOf("externref") || unbox.results != listOf("externref")) unsupported("box helpers for non-host handles")
        return boxImport(box) to boxImport(unbox)
    }

    private fun ktIdent(t: String) = t.replace("?", "Opt").filter { it.isLetterOrDigit() }

    private val boxHelpers = HashSet<String>()

    private fun guard(key: String, f: () -> Unit) {
        val outer = at
        at = key
        try {
            f()
        } catch (e: Unsupported) {
            skipped += "$key: ${e.message}"
        } finally {
            at = outer
        }
    }

    class Output(
        val files: Map<String, String>,
        val links: List<Pair<String, Import>>,
        val skipped: List<String>,
        val warnings: List<String>,
        val app: String?,
    )

    fun run(): Output {
        for (m in low.members) {
            if (!m.import || m.kind != "set" || m.isStatic) continue
            pendingSetters.putIfAbsent((m.owner ?: m.namespace.joinToString(".")) to m.name, m)
        }
        for (c in low.consts) guard("const ${c.owner?.let { "$it." } ?: c.namespace.joinToString("") { "$it." }}${c.name}") { constant(c) }
        for (m in low.members) {
            for (w in m.warnings) warnings += "${m.key}: $w"
            guard(m.key) { if (m.import) importMember(m) else exportMember(m) }
        }
        for (d in low.decls) {
            if (d.kind == "class" && d.export) guard("box ${d.path}") { exportOut.append(classBox(d)) }
        }
        val enumOut = StringBuilder()
        val boxed = HashSet<String>()
        fun box(d: DeclL) {
            if (boxed.add(d.path)) guard("box ${d.path}") {
                eraseToAny = true
                try {
                    enumOut.append(enumBox(d))
                } finally {
                    eraseToAny = false
                }
            }
        }
        for (d in low.decls) if (d.kind == "enum") box(d)
        // A trampoline's conversions may name an enum, and an enum's arm a
        // function type: each is written once the other has named it.
        val tramp = StringBuilder()
        val boxes = StringBuilder()
        var i = 0
        var j = 0
        fun enum(l: EnumL) {
            guard("enum ${l.path}") {
                eraseToAny = true
                try {
                    enumOut.append(enumText(l))
                } finally {
                    eraseToAny = false
                }
            }
        }
        do {
            while (i < trampolines.size || j < enums.size) {
                while (i < trampolines.size) {
                    val (ty, r) = trampolines.entries.elementAt(i++)
                    guard(r.trampoline) { tramp.append(trampoline(ty, r)) }
                    guard("box ${ty}") { boxes.append(callbackBox(r)) }
                }
                while (j < enums.size) enum(enums.values.elementAt(j++))
            }
            // What was written since a `T?!`'s turn may be the first to pass it to JS, or to read it.
            val late = enums.values.filter { l ->
                l.origin == "nested" && listOf(true, false).any { nestedNamed(l, it) && (l.path to it) !in nestedWritten }
            }
            late.forEach { enum(it) }
        } while (late.isNotEmpty() || i < trampolines.size || j < enums.size)
        tramp.append(boxes)
        val pdir = pkg.replace('.', '/')
        val files = LinkedHashMap<String, String>()
        val header = "// Generated by kotlin-bindgen from the lowered IR. Do not edit.\n"
        files["$pdir/flat/Flat.kt"] = header +
            "@file:OptIn(kotlin.wasm.ExperimentalWasmInterop::class, kotlin.js.ExperimentalJsExport::class)\n\npackage $flatPkg\n\n" +
            flatOut
        val errorOut = errorTypes.values.joinToString("") { it.text.toString() }
        val aliases = aliasText()
        val typed = aliases + structText() + typedText() + futureOut + enumOut + errorOut
        val quiet = if (deprecates) "@file:Suppress(\"DEPRECATION\")\n" else ""
        files["$pdir/Bindings.kt"] = header + quiet + "@file:OptIn(kotlin.js.ExperimentalWasmJsInterop::class)\n\npackage $pkg\n\n" + typed
        if (tuples.isNotEmpty()) {
            files["$pdir/Tuples.kt"] = header + "package $pkg\n" + tuples.joinToString("") { n ->
                val ps = (0 until n).map { "T$it" }
                val fields = ps.mapIndexed { i, t -> "val ${tupleField(i)}: $t" }
                "\n/** A ${n}-tuple. */\ndata class Tuple$n<${ps.joinToString()}>(${fields.joinToString()})\n"
            }
        }
        if (exportOut.isNotEmpty() || tramp.isNotEmpty()) {
            files["$pdir/Exports.kt"] = header + quiet +
                "@file:OptIn(kotlin.wasm.ExperimentalWasmInterop::class, kotlin.js.ExperimentalJsExport::class)\n\npackage $pkg\n\n" +
                "import kotlin.wasm.WasmExport\n\n" + exportOut + tramp
        }
        return Output(files, links, skipped, warnings.toList(), appText())
    }

    private fun typedText(): String {
        val out = StringBuilder()
        val tparams = { d: DeclL -> if (d.tparams.isEmpty()) "" else "<${d.tparams.joinToString { "${sanitize(it.name)} : JsAny?" }}>" }
        val maps = mutableListOf<Pair<Int, DeclL>>()
        for (d in classes.values) {
            if (d.path in libNames) continue
            if (d.typeLevel) {
                maps += out.length to d
                continue
            }
            val statics = groups[d.path]?.statics?.takeIf { it.isNotEmpty() }?.let { deprecated("", d.deprecated) + "object ${typeName(d.path)}Static {\n${it.toString().trimEnd()}\n}\n\n" } ?: ""
            // An exported class is the app's, and its constants are still the bindings'.
            if (d.kind == "class" && d.export) {
                out.append(statics)
                continue
            }
            // An external interface has any number of supertypes, so what a class implements is one as what it extends is.
            val parents = (d.extends + d.implements).mapNotNull { base ->
                val pd = classes[base.path]?.takeIf { !(it.kind == "class" && it.export) } ?: return@mapNotNull null
                hostType(pd.path, base.args)
            }.ifEmpty { listOf("JsAny") }
            out.append(kdoc("", assocDoc(d))).append(deprecated("", d.deprecated))
            out.append("external interface ${typeName(d.path)}${tparams(d)} : ${parents.joinToString()}\n\n")
            groups[d.path]?.let { out.append(it.methods) }
            out.append(statics)
        }
        // A `type interface` is the type alone, at its place: where a type names it as a map, and in a lib's
        // bindings, which the bindings over them name it from.
        for ((at, d) in maps.asReversed()) {
            if (low.lib == null && d.path !in named) continue
            out.insert(at, kdoc("", d.doc) + deprecated("", d.deprecated) + "external interface ${typeName(d.path)}${tparams(d)} : JsAny\n\n")
        }
        out.append(topLevel)
        for ((name, n) in namespaces.children) out.append(nsRender(name, n, top = true)).append("\n\n")
        return out.toString()
    }

    /** `d`'s doc, noting the row each associated type reads as: an erased parameter reads the first. */
    private fun assocDoc(d: DeclL): String? {
        if (d.assoc.isEmpty()) return d.doc
        val notes = d.assoc.joinToString("\n") { a -> "`${a.name}` reads as `${a.rows.first().second}`: `${a.param}` is erased to `${a.rows.first().first}`, its first row." }
        return d.doc?.let { "$it\n\n$notes" } ?: notes
    }

    private fun appText(): String? {
        if (appOut.isEmpty() && appClasses.isEmpty()) return null
        val out = StringBuilder("package $appPkg\n\nimport $pkg.*\n\n").append(appOut)
        for ((path, members) in appClasses) {
            val ctor = members.firstOrNull { it.startsWith("new(") }?.removePrefix("new")?.removeSuffix("") ?: "()"
            val statics = members.filter { it.startsWith("static ") }.map { it.removePrefix("static ") }
            val inst = members.filter { !it.startsWith("new(") && !it.startsWith("static ") && !it.startsWith("set ") }
            val setters = members.filter { it.startsWith("set ") }.map { it.removePrefix("set ") }.toSet()
            out.append("class ${typeName(path)}$ctor {\n")
            for (x in inst) {
                val v = if (x.startsWith("val ") && x.removePrefix("val ").substringBefore(':').trim() in setters) "var" + x.removePrefix("val").replace(" get() = ", " = ") else x
                out.append("    $v\n")
            }
            if (statics.isNotEmpty()) out.append("    companion object {\n").append(statics.joinToString("") { "        $it\n" }).append("    }\n")
            out.append("}\n\n")
        }
        return out.toString()
    }
}
