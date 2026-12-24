#![cfg(target_arch = "wasm32")]

// The tests of a setter that throws, which no `.d.ts` lowers to, from the
// IR written by hand in `ir/setter-throws.tw`: a setter catches the
// classes its `throws` names, and a bare `throws` as the `--error-type`
// of the IR's header.
use js_sys::{Function, JsString, Object, RangeError, TypeError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

use ts_gen_integration_tests::setter_throws::{
    gauge, set_gauge, Kept, Meter, Reading, ReadingBuilder, Sample,
};
use ts_gen_integration_tests::CaughtError;

// The IR has no backing module, so the globals are installed before the
// tests read them. A `GuardedReading` is a `Reading` whose writes throw.
pub(super) fn eval(js: &str) -> JsValue {
    js_sys::eval(
        "globalThis.Meter ??= class Meter {
            static #limit = 10;
            static #unit = 'bar';
            #level = 0;
            #label = 'meter';
            static get limit() { return Meter.#limit; }
            static set limit(value) {
                if (value < 0) throw new RangeError('a limit below zero');
                Meter.#limit = value;
            }
            static get unit() { return Meter.#unit; }
            static set unit(value) {
                if (value === '') throw new TypeError('an empty unit');
                Meter.#unit = value;
            }
            get level() { return this.#level; }
            set level(value) {
                if (value < 0) throw new RangeError('a level below zero');
                this.#level = value;
            }
            get label() { return this.#label; }
            set label(value) {
                if (value === '') throw new TypeError('an empty label');
                this.#label = value;
            }
        };
        globalThis.GuardedReading ??= class GuardedReading {
            #scale;
            #note;
            level = 1;
            get scale() { return this.#scale; }
            set scale(value) {
                if (value < 0) throw new RangeError('a scale below zero');
                this.#scale = value;
            }
            get note() { return this.#note; }
            set note(value) {
                if (value === '') throw new TypeError('an empty note');
                this.#note = value;
            }
        };",
    )
    .unwrap();
    js_sys::eval(js).unwrap()
}

/// What `write` throws past the Rust it runs, which catches nothing, or
/// `undefined`. The `level` of a plain object, as a factory makes one,
/// rejects a write below zero meanwhile.
pub(super) fn thrown(write: impl FnMut() + 'static) -> JsValue {
    let write = Closure::<dyn FnMut()>::new(write);
    let attempt: Function = Function::new_with_args(
        "write",
        "Object.defineProperty(Object.prototype, 'level', {
            configurable: true,
            set(value) {
                if (value < 0) throw new RangeError('a level below zero');
                Object.defineProperty(this, 'level', {
                    value, writable: true, enumerable: true, configurable: true,
                });
            },
        });
        try { write(); } catch (e) { return e; } finally { delete Object.prototype.level; }",
    );
    attempt.call1(&JsValue::UNDEFINED, write.as_ref()).unwrap()
}

#[wasm_bindgen_test]
fn a_setter_is_an_error_of_the_class_it_names() {
    let meter: Meter = eval("new Meter()").unchecked_into();
    let error: RangeError = meter.set_level(-1.0).unwrap_err();
    assert_eq!(error.message(), "a level below zero");
    assert_eq!(meter.level(), 0.0);
    assert!(meter.set_level(2.0).is_ok());
    assert_eq!(meter.level(), 2.0);
    // A bare `throws` is an error of the error type.
    let CaughtError(error) = meter.set_label("").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert!(meter.set_label("b").is_ok());
    assert_eq!(meter.label(), "b");
}

#[wasm_bindgen_test]
fn a_static_setter_is_an_error_of_the_class_it_names() {
    eval("");
    let error: RangeError = Meter::set_limit(-1.0).unwrap_err();
    assert_eq!(error.message(), "a limit below zero");
    assert!(Meter::set_limit(5.0).is_ok());
    assert_eq!(Meter::limit(), 5.0);
    let CaughtError(error) = Meter::set_unit("").unwrap_err();
    assert!(error.is_instance_of::<TypeError>());
    assert!(Meter::set_unit("psi").is_ok());
    assert_eq!(Meter::unit(), "psi");
}

// A variable's accessors catch by the rule a property's do.
#[wasm_bindgen_test]
fn a_variable_s_bare_throws_is_a_result_of_the_error_type() {
    eval("globalThis.gauge = 2");
    let read: Result<f64, CaughtError> = gauge();
    assert_eq!(read.unwrap(), 2.0);
    let written: Result<(), CaughtError> = set_gauge(3.0);
    assert!(written.is_ok());
    assert_eq!(eval("globalThis.gauge"), 3.0);
}

#[wasm_bindgen_test]
fn a_dictionary_s_setter_is_an_error_of_the_class_it_names() {
    let reading: Reading = eval("new GuardedReading()").unchecked_into();
    let error: RangeError = reading.set_scale(-1.0).unwrap_err();
    assert_eq!(error.message(), "a scale below zero");
    assert_eq!(reading.scale(), None);
    assert!(reading.set_scale(2.0).is_ok());
    assert_eq!(reading.scale(), Some(2.0));
}

#[wasm_bindgen_test]
fn a_dictionary_s_helpers_write_what_its_setters_take() {
    let reading = Reading::builder(3.0).scale(2.0).note("n").build();
    assert_eq!(reading.level(), 3.0);
    assert_eq!(reading.scale(), Some(2.0));
    assert_eq!(reading.note().as_deref(), Some("n"));
    assert_eq!(Object::keys(&reading).length(), 3);
    assert_eq!(Object::keys(&Reading::new(4.0)).length(), 1);

    // A parent's setter is written on the dictionary that inherits it.
    let sample = Sample::builder(1.0).scale(2.0).count(3.0).build();
    assert_eq!(sample.kind(), "sample");
    assert_eq!(sample.level(), 1.0);
    assert_eq!(sample.scale(), Some(2.0));
    assert_eq!(sample.count(), Some(3.0));

    let (a, b) = (JsString::from("a"), JsString::from("b"));
    let kept = Kept::builder(&a).rest(&[b]).build();
    assert_eq!(kept.item(), "a");
    assert_eq!(kept.rest().unwrap(), ["b"]);
}

// A factory and a builder return no `Result`: what a write of theirs
// throws is thrown on, as JS threw it.
#[wasm_bindgen_test]
fn a_write_a_dictionary_s_helper_makes_is_not_caught() {
    let reading: Reading = eval("new GuardedReading()").unchecked_into();
    let builder = reading.clone();
    let error = thrown(move || drop(ReadingBuilder::from(builder.clone()).scale(-1.0)));
    let error: RangeError = error.dyn_into().unwrap();
    assert_eq!(error.message(), "a scale below zero");
    assert_eq!(reading.scale(), None);

    let error = thrown(|| drop(Reading::new(-1.0)));
    let error: RangeError = error.dyn_into().unwrap();
    assert_eq!(error.message(), "a level below zero");
    let error = thrown(|| drop(Sample::builder(-1.0)));
    assert!(error.is_instance_of::<RangeError>());
    assert!(thrown(|| assert_eq!(Reading::new(1.0).level(), 1.0)).is_undefined());
}
