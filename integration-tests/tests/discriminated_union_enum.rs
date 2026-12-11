#![cfg(target_arch = "wasm32")]

use js_sys::ArrayBuffer;
use ts_gen_integration_tests::discriminated_union_enum::{
    Attachment, AttachmentDisposition, Payload, Reply, ReplyCode,
};

// This fixture has no backing JavaScript module, so it provides compile-only
// coverage that branch factories call the merged setter: a literal
// discriminant is passed as its enum variant, and a narrowed field calls its
// member's overload.
#[allow(dead_code)]
fn discriminated_union_enum_compile() {
    let inline: Attachment = Attachment::builder_inline("cid").build();
    let _: Attachment = Attachment::builder_attachment("a.txt").build();
    inline.set_disposition(AttachmentDisposition::Attachment);

    let ok: Reply = Reply::builder_200("body").build();
    let _: Reply = Reply::builder_404("missing").build();
    ok.set_code(ReplyCode::N404);

    let _: Payload = Payload::new_text("hi");
    let _: Payload = Payload::new_binary(&ArrayBuffer::new(1));
}
