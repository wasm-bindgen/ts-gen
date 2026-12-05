// Fixture: a union's enum named by its arms in more than 64 characters
// keeps its leading arms and counts the rest.

interface Speech {
  /** No alias: the leading arms, then how many more. */
  voice: "alloy" | "ash" | "ballad" | "coral" | "echo" | "fable" | "nova" | "onyx" | "sage" | "shimmer" | "verse" | "marin" | "cedar" | "amber" | "breeze" | "cove" | "ember" | "juniper" | "maple" | "vale";
  /** An alias names its union whole, at any length. */
  language: Language;
  /** The alias's arms written out are the alias's enum. */
  spoken: "afrikaans" | "arabic" | "armenian" | "azerbaijani" | "belarusian" | "bosnian" | "bulgarian" | "catalan" | "chinese" | "croatian" | "czech" | "danish" | "dutch" | "english" | "estonian" | "finnish" | "french" | "galician" | "german" | "greek";
  /** Every other string is no arm of the name, nor of the count. */
  accent: "received" | "estuary" | "scouse" | "geordie" | "brummie" | "cockney" | "yorkshire" | "glaswegian" | "cardiff" | "belfast" | string;
}

type Language = "afrikaans" | "arabic" | "armenian" | "azerbaijani" | "belarusian" | "bosnian" | "bulgarian" | "catalan" | "chinese" | "croatian" | "czech" | "danish" | "dutch" | "english" | "estonian" | "finnish" | "french" | "galician" | "german" | "greek";

/** An argument, a return and a property of one union share its enum. */
declare function speak(voice: "alloy" | "ash" | "ballad" | "coral" | "echo" | "fable" | "nova" | "onyx" | "sage" | "shimmer" | "verse" | "marin" | "cedar" | "amber" | "breeze" | "cove" | "ember" | "juniper" | "maple" | "vale"): void;
declare function spoken(): "alloy" | "ash" | "ballad" | "coral" | "echo" | "fable" | "nova" | "onyx" | "sage" | "shimmer" | "verse" | "marin" | "cedar" | "amber" | "breeze" | "cove" | "ember" | "juniper" | "maple" | "vale";

declare class WorkersAiTextGenerationMessagesContentPartImageUrl {
  readonly url: string;
}
declare class WorkersAiTextGenerationMessagesContentPartInputAudio {
  readonly data: string;
}

declare class WorkersAiTextGenerationMessagesContentPartImageUrlWithDetail {
  readonly detail: string;
}

declare class Message {
  /** A first arm within the kept length stands alone before the count. */
  readonly content: string | WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio;
  /** A first arm longer than the kept length is kept whole. */
  readonly part: WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio | string | number;
  /** With one short arm after it the count would be no shorter. */
  readonly image: WorkersAiTextGenerationMessagesContentPartImageUrlWithDetail | string;
}
declare function content(): string | WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio;
declare function send(content: string | WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio): void;

// Two unions of the same leading arms and as many more want one name: the
// second takes a number.
interface Codes {
  request: "server_error" | "rate_limit_exceeded" | "invalid_prompt" | "vector_store_timeout" | "invalid_image" | "invalid_image_format";
  upload: "server_error" | "rate_limit_exceeded" | "invalid_prompt" | "empty_image_file" | "image_too_large" | "image_too_small";
}

interface Connection {
  /** 64 characters: unchanged. */
  phase: "connecting" | "negotiating" | "established" | "reconnecting" | "disconnected";
  /** 65 characters: shortened. */
  state: "connecting" | "negotiating" | "established" | "reconnecting" | "disconnecting";
}

// An alias of classes is a trait under per-monomorphization, by its own
// name; its arms written out share it.
type MessagePart = WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio | WorkersAiTextGenerationMessagesContentPartImageUrlWithDetail;
declare function attach(part: MessagePart): MessagePart;
declare function attached(): WorkersAiTextGenerationMessagesContentPartImageUrl | WorkersAiTextGenerationMessagesContentPartInputAudio | WorkersAiTextGenerationMessagesContentPartImageUrlWithDetail;
