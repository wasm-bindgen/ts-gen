// Fixture: a Rust identifier is its JS name cased as web-sys cases it,
// bound by `js_name` and `js_class` where the two differ.

declare class DOMTokenList {
  constructor();
  readonly length: number;
  item(index: number): string | null;
  static supports(token: string): boolean;
}

declare class HTMLHRElement {
  noShade: boolean;
}

declare class SVGGElement {}

declare class XMLHttpRequest {
  constructor();
  responseXML: string;
  open(method: string, url: URL): void;
}

declare class WebGL2RenderingContext {
  readonly MAX_3D_TEXTURE_SIZE: number;
  texImage3D(target: number): void;
  getParameter(pname: number): DOMTokenList | WEBGL_draw_buffers | CanvasRenderingContext2D;
}

declare class CanvasRenderingContext2D {
  scale3d(x: number): void;
  drawImage(image: HTMLHRElement | SVGGElement): void;
}

interface WEBGL_draw_buffers {
  readonly MAX_DRAW_BUFFERS_WEBGL: number;
  drawBuffersWEBGL(buffers: number[]): void;
}

interface GPUSupportedLimits {
  maxTextureDimension2D?: number;
  maxTextureDimension3D?: number;
}

type GPUSize = "1D" | "2D";

// An arm is cased as a type is, and `""` is `Empty`.
type VideoPixelFormat = "BGRA" | "I420A" | "no-referrer" | "NOT_FOUND" | "";

// A constant is its words in upper case, and a name made up of a
// property's keeps the boundaries of its words.
declare class Node {
  static readonly ELEMENT_NODE: 1;
  readonly MAX_COMBINED_UNIFORM_BLOCKS: 2 | 3;
  format: VideoPixelFormat;
}

declare class Element {
  getElementById(id: string): Element | null;
  classList: DOMTokenList;
  innerHTML: string;
}

// Two names that case alike are numbered: the one spelled as the Rust
// name keeps it.
declare class URL {
  constructor(url: string);
  static canParse(url: string): boolean;
}
declare class Url {
  href: string;
}

declare function requestLimits(limits: GPUSupportedLimits, size: GPUSize): URL;

// A type parameter is cased as a type is, on an alias as on a class.
type Handler<PARAMS> = (p: PARAMS) => void;
type Pair<TKey, T_VALUE> = [TKey, T_VALUE];
type Maybe<t> = t | null;
declare function on(h: Handler<string>): Pair<string, number>;
declare function maybe(): Maybe<string>;

// One cased as a name the output spells bare is numbered past it, and
// an alias drops the one its type doesn't name.
type Listed<array> = Element[];
type Later<PROMISE> = () => Promise<Element>;
type Items<array> = array[];
declare class Bag<array> {
  items(): array[];
  pick<promise>(x: promise): Promise<promise>;
}
