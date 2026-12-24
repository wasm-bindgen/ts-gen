#![cfg(target_arch = "wasm32")]
// A deprecated binding warns where it is named, and is otherwise the
// binding it would be: each of these calls through.
#![allow(deprecated)]

use wasm_bindgen_test::*;

use ts_gen_integration_tests::deprecated::*;

// The fixture has no backing module, so the globals are installed before
// the bindings first read them.
fn install() {
    js_sys::eval(
        "globalThis.Socket = class Socket {
            constructor(url) { this.url = url; this.state = 1; this.protocol = 'a'; }
            close() { this.state = 3; }
            send(data) { globalThis.sent.push(typeof data); }
            static open(url) { return new Socket(`open:${url}`); }
        };
        globalThis.Channel = class Channel extends globalThis.Socket {
            get id() { return 7; }
        };
        globalThis.connect = (url) => new globalThis.Channel(url);
        globalThis.open = (url) => new globalThis.Socket(url);
        globalThis.Sockets = { count: () => 2 };
        globalThis.defaultTimeout = 30;
        globalThis.sent = [];",
    )
    .unwrap();
}

#[wasm_bindgen_test]
fn a_deprecated_member_calls_through() {
    install();
    let socket = Socket::new("ws://a").unwrap();
    assert_eq!(socket.url(), "ws://a");
    assert_eq!(socket.state(), 1.0);
    assert_eq!(socket.close(), Ok(()));
    assert_eq!(socket.state(), 3.0);
    socket.set_protocol("b");
    assert_eq!(socket.protocol(), "b");
    // One overload of two is deprecated, and both are the one method.
    socket.send("text").unwrap();
    socket.send_with_slice(&[1]).unwrap();
    let sent = js_sys::eval("globalThis.sent.join()").unwrap();
    assert_eq!(sent.as_string().as_deref(), Some("string,object"));
    assert_eq!(Socket::open("b").unwrap().url(), "open:b");
}

#[wasm_bindgen_test]
fn a_deprecated_declaration_calls_through() {
    install();
    assert_eq!(open("c").unwrap().url(), "c");
    assert_eq!(default_timeout(), 30.0);
    assert_eq!(sockets::count().unwrap(), 2.0);
    // A deprecated class is its doc's to say: a use of it doesn't warn.
    let channel: Socket = connect("d").unwrap();
    assert_eq!(channel.url(), "d");
    assert_eq!(ReadyState::Closing as u32, 2);
}

#[wasm_bindgen_test]
fn a_deprecated_field_is_set_by_its_builder() {
    let options = SocketOptions::builder()
        .protocols(&["a".to_string()])
        .timeout(1.0)
        .build();
    assert_eq!(options.protocols(), Some(vec!["a".to_string()]));
    options.set_protocols(&["b".to_string()]);
    assert_eq!(options.protocols(), Some(vec!["b".to_string()]));
    assert_eq!(options.timeout(), Some(1.0));
}

#[wasm_bindgen_test]
fn a_deprecated_constant_is_the_constant_it_would_be() {
    assert_eq!((Socket::OPEN, Socket::CLOSED), (1.0, 3.0));
    assert_eq!(Socket::MAX_FRAME, 65536.0);
    assert_eq!((sockets::LIMIT, sockets::BACKLOG), (8.0, 16.0));
    assert_eq!(MAX_SOCKETS, 16.0);
    // A deprecated object of constants is a deprecated module.
    assert_eq!((states::OPEN, states::CLOSING), (1.0, 2.0));
    assert_eq!((Port::DEFAULT, Port::SECURE), (80.0, 443.0));
    assert_eq!(Buffer::CAPACITY, 4096.0);
}
