// What of workers-types never throws, which upstream doesn't state:
// `workers.d.ts` layers this file on it. A method, a function or a
// constructor it doesn't name throws, as TypeScript leaves each to, so one
// an upgrade adds is a `Result` until it is read. A getter and a setter
// don't, and what returns a promise rejects it.
//
// Each is read from workerd's source at v1.20261030.1, which the
// declarations are generated from, for what a binding typed by them can
// pass: any value of an argument's type, to an object in any state, in a
// request or out of one, at any compatibility date from 2025-01-01 with no
// flag set, whatever a later date turns on. None of these checks a value
// or a state, needs the I/O context, serializes what it is given, calls a
// listener, or exists under a flag alone. Four things are not counted as a
// throw:
//
// * The conversion of an argument that has its declared type, the read of
//   a dictionary's fields included.
// * A string of more bytes than V8's longest, as running out of memory
//   isn't.
// * What only a callback the call is given throws: the `forEach`es.
// * What a setter or a hook the application puts on an intrinsic throws.
//
// A binding whose implementation workerd doesn't have is not named, nor is
// a handler a Worker implements, nor what a side file can't name: a member
// of a namespace, and one keyed by a symbol.

declare class DOMException {
  /** @throws {never} */ constructor();
}
interface Console {
  /** @throws {never} */ clear(): unknown;
  /** @throws {never} */ count(): unknown;
  /** @throws {never} */ countReset(): unknown;
  /** @throws {never} */ groupEnd(): unknown;
  /** @throws {never} */ time(): unknown;
  /** @throws {never} */ timeEnd(): unknown;
  /** @throws {never} */ timeStamp(): unknown;
}
interface ServiceWorkerGlobalScope {
  /** @throws {never} */ queueMicrotask(): unknown;
}
/** @throws {never} */ declare function queueMicrotask(): unknown;
interface Immediate {
  /** @throws {never} */ ref(): unknown;
  /** @throws {never} */ unref(): unknown;
  /** @throws {never} */ hasRef(): unknown;
}
interface DurableObjectId {
  /** @throws {never} */ toString(): unknown;
  /** @throws {never} */ equals(): unknown;
}
declare class WebSocketRequestResponsePair {
  /** @throws {never} */ constructor();
}
declare class Event {
  /** @throws {never} */ constructor();
  /** @throws {never} */ stopImmediatePropagation(): unknown;
  /** @throws {never} */ preventDefault(): unknown;
  /** @throws {never} */ stopPropagation(): unknown;
  /** @throws {never} */ composedPath(): unknown;
}
declare class EventTarget {
  /** @throws {never} */ constructor();
}
declare class AbortController {
  /** @throws {never} */ constructor();
}
declare class CustomEvent {
  /** @throws {never} */ constructor();
}
declare class TextEncoder {
  /** @throws {never} */ constructor();
}
declare class MessageEvent {
  /** @throws {never} */ constructor();
}
declare class FormData {
  /** @throws {never} */ constructor();
  /** @throws {never} */ append(): unknown;
  /** @throws {never} */ delete(): unknown;
  /** @throws {never} */ get(): unknown;
  /** @throws {never} */ getAll(): unknown;
  /** @throws {never} */ has(): unknown;
  /** @throws {never} */ set(): unknown;
  /** @throws {never} */ entries(): unknown;
  /** @throws {never} */ keys(): unknown;
  /** @throws {never} */ values(): unknown;
  /** @throws {never} */ forEach(): unknown;
}
declare class HTMLRewriter {
  /** @throws {never} */ constructor();
  /** @throws {never} */ onDocument(): unknown;
}
interface Headers {
  /** @throws {never} */ getSetCookie(): unknown;
  /** @throws {never} */ forEach(): unknown;
  /** @throws {never} */ entries(): unknown;
  /** @throws {never} */ keys(): unknown;
  /** @throws {never} */ values(): unknown;
}
declare class Response {
  /** @throws {never} */ static error(): unknown;
}
interface R2Bucket {
  /** @throws {never} */ resumeMultipartUpload(): unknown;
}
interface R2Checksums {
  /** @throws {never} */ toJSON(): unknown;
}
declare class TextEncoderStream {
  /** @throws {never} */ constructor();
}
declare class ByteLengthQueuingStrategy {
  /** @throws {never} */ constructor();
}
declare class CountQueuingStrategy {
  /** @throws {never} */ constructor();
}
interface TraceItemFetchEventInfoRequest {
  /** @throws {never} */ getUnredacted(): unknown;
}
interface UnsafeTraceMetrics {
  /** @throws {never} */ fromTrace(): unknown;
}
declare class URL {
  /** @throws {never} */ toJSON(): unknown;
  /** @throws {never} */ toString(): unknown;
  /** @throws {never} */ static canParse(): unknown;
  /** @throws {never} */ static parse(): unknown;
}
interface URLSearchParams {
  /** @throws {never} */ append(): unknown;
  /** @throws {never} */ delete(): unknown;
  /** @throws {never} */ get(): unknown;
  /** @throws {never} */ getAll(): unknown;
  /** @throws {never} */ has(): unknown;
  /** @throws {never} */ set(): unknown;
  /** @throws {never} */ sort(): unknown;
  /** @throws {never} */ entries(): unknown;
  /** @throws {never} */ keys(): unknown;
  /** @throws {never} */ values(): unknown;
  /** @throws {never} */ forEach(): unknown;
  /** @throws {never} */ toString(): unknown;
}
interface SqlStorageCursor {
  /** @throws {never} */ raw(): unknown;
}
interface Performance {
  /** @throws {never} */ now(): unknown;
}
interface PerformanceNodeTiming {
  /** @throws {never} */ toJSON(): unknown;
}
interface PerformanceMark {
  /** @throws {never} */ toJSON(): unknown;
}
interface PerformanceMeasure {
  /** @throws {never} */ toJSON(): unknown;
}
interface PerformanceObserverEntryList {
  /** @throws {never} */ getEntries(): unknown;
  /** @throws {never} */ getEntriesByType(): unknown;
  /** @throws {never} */ getEntriesByName(): unknown;
}
interface PerformanceEntry {
  /** @throws {never} */ toJSON(): unknown;
}
interface PerformanceObserver {
  /** @throws {never} */ disconnect(): unknown;
  /** @throws {never} */ takeRecords(): unknown;
}
interface EventCounts {
  /** @throws {never} */ get(): unknown;
  /** @throws {never} */ has(): unknown;
  /** @throws {never} */ entries(): unknown;
  /** @throws {never} */ keys(): unknown;
  /** @throws {never} */ values(): unknown;
  /** @throws {never} */ forEach(): unknown;
}
interface D1Database {
  /** @throws {never} */ prepare(): unknown;
  /** @throws {never} */ withSession(): unknown;
}
interface D1DatabaseSession {
  /** @throws {never} */ prepare(): unknown;
  /** @throws {never} */ getBookmark(): unknown;
}
interface ImagesBinding {
  /** @throws {never} */ text(): unknown;
}
interface ImageTransformer {
  /** @throws {never} */ transform(): unknown;
}
declare module "cloudflare:durable-objects" {
  /** @throws {never} */ function retryable(): unknown;
}
declare module "cloudflare:node" {
  /** @throws {never} */ function connectHandler(): unknown;
}
