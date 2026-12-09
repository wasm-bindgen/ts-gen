@file:OptIn(ExperimentalWasmDsl::class)

import org.jetbrains.kotlin.gradle.ExperimentalWasmDsl

plugins { kotlin("multiplatform") version "2.5.0-Beta2" }

repositories { mavenCentral() }

kotlin {
    wasmJs {
        outputModuleName.set("probe")
        nodejs()
        binaries.executable()
    }
    // The bindings are Kotlin/Wasm's JS interop, which is still experimental.
    compilerOptions { optIn.add("kotlin.js.ExperimentalWasmJsInterop") }
    // The bindings kotlin-bindgen writes, and a twin's app where `app` names it (see run.sh).
    sourceSets.wasmJsMain {
        kotlin.srcDir("build/bindings")
        providers.gradleProperty("app").orNull?.let { kotlin.setSrcDirs(listOf("build/bindings", it)) }
    }
}
