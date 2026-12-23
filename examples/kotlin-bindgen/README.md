# kotlin-bindgen

An example language generator over the ts-gen IR, written in Kotlin. It
reads `ts-gen --json`'s output under the profile `all-host, results =
single, throws = js` and writes Kotlin/Wasm externals. Kotlin/Wasm names
its own imports, so it also writes a `links.tsv`, and its `link` command
renames the compiled module's imports to the keys the bridge reads.

It is an example of a language project built on ts-gen, not a language
target of ts-gen: the lowered JSON is all it reads, and `ts-gen --bridge`
supplies the JS side of the module it binds.

```sh
./gradlew installDist   # JDK 21
kotlin-bindgen <lowered.json> <out-dir> [--package <pkg>] [--app-package <pkg>] [--lib <name>=<pkg>]... [--runtime]
kotlin-bindgen link <in.wasm> <links.tsv>... -o <out.wasm>
```

A constant of the IR (`static const ELEMENT_NODE: u16 = 1;`) is a
`const val` of its value, with no import behind it: in the `object
<Class>Static` that holds a class's statics, an enum's companion, a
namespace's `object` (`<Name>_` beside a type of its name), or at the top
level. A deprecated one is `@Deprecated`, as any member is.

[example](example) is a Cloudflare Worker written in Kotlin over the
generator's output for workers-types.

`just test-kotlin` runs the tests (`tests/kotlin.rs`): snapshots of every
fixture, Kotlin/Wasm compiles that check each module's imports and exports
against the lowered layouts, and the example under Node.
