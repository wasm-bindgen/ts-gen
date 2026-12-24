#![cfg(target_arch = "wasm32")]

use js_sys::JsString;
use wasm_bindgen::JsValue;

use ts_gen_integration_tests::split_interface_var::{
    streams, Event, Leading, MessageEvent, MessageEventInit, Named, Plain, ReadableStream,
};

// Compile-only: an interface split around its `declare var` is one class,
// with each block's members, the var's constructors and statics, and the
// parent its blocks extend.
#[allow(dead_code)]
fn split_interfaces_compile() -> Result<(), JsValue> {
    let message: MessageEvent = MessageEvent::new("message")?;
    let _: &Event = message.as_ref();
    let typed: MessageEvent<JsString> =
        MessageEvent::new_with_event_init_dict("message", &MessageEventInit::new_typed())?;
    let _: JsString = typed.data();
    typed.init_message_event("message")?;

    let stream: ReadableStream<JsString> = ReadableStream::new_typed()?;
    let _: bool = stream.locked();
    let _: ReadableStream<JsString> = stream.values()?;
    let _: ReadableStream = ReadableStream::new_bytes()?;

    let leading: Leading<JsString> = Leading::new(&JsString::from("a"))?;
    let _: Leading<JsString> = Leading::of(&leading.value())?;
    leading.reset()?;
    leading.close()?;
    let _: &Event = leading.as_ref();

    let plain: Plain = Plain::new(1.0)?;
    plain.more()?;
    let _: &Event = plain.as_ref();

    let named: Named<JsString> = Named::new(&JsString::from("a"))?;
    named.more()?;
    let _: &Event = named.as_ref();

    let chunk: streams::Chunk<JsString> = streams::Chunk::new(&JsString::from("a"))?;
    chunk.more()?;
    let _: &Event = chunk.as_ref();
    Ok(())
}
