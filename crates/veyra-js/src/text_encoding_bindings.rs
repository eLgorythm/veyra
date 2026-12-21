//! `TextEncoder` / `TextDecoder` (M177, chain item 21) —
//! Encoding Standard §7.2–§7.4, `[Exposed=*]` (window AND
//! worker scope, one install function reused by both).
//!
//! The label table, legacy decoders, and incremental decoder
//! state come from `encoding_rs` 0.8.44 (the WHATWG Encoding
//! Standard implementation); the bindings are hand-written and
//! the crate never leaks into the JS surface. Throws are plain
//! JS `RangeError` / `TypeError` (native Boa errors) — never
//! DOMExceptions (M175's `throw_dom_exception` is NOT used
//! here; the spec names these two explicitly).
//!
//! USVString: the input `JsString` is walked with
//! `code_points()`, which yields `CodePoint::UnpairedSurrogate`
//! for lone surrogates — each becomes U+FFFD before encoding
//! (verified against the Boa string path, not assumed from
//! `to_string()` lossy conversion). `encodeInto`'s `read` is
//! counted in UTF-16 code units over that same walk, stopping
//! at a code-point boundary when the destination is too small.
//!
//! BOM: `ignoreBOM: false` uses
//! `new_decoder_with_bom_removal` (strips one leading BOM for
//! UTF-8/UTF-16LE/BE, never morphs encoding — BOM *sniffing*
//! would be wrong here, the label decides); `ignoreBOM: true`
//! uses `new_decoder_without_bom_handling` (U+FEFF surfaces as
//! a character).
//!
//! Decoder lifecycle: the `encoding_rs::Decoder` is created
//! lazily and kept across `decode(..., {stream: true})` calls;
//! a non-stream call flushes (`last: true`) and resets, and a
//! `fatal` error throws `TypeError` and resets (spec §7.2).
//! Label resolution is `Encoding::for_label_no_replacement` —
//! unknown labels AND `replacement`-encoding labels both yield
//! `None` → `RangeError`, exactly the constructor rule.
//!
//! Out of scope (plan §1.4): `TextDecoderStream` /
//! `TextEncoderStream` (Streams API Tier 2); document charset
//! decoding (`veyra-net/src/decode.rs`, M147) is NOT rewired.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::builtins::typed_array::TypedArrayKind;
use boa_engine::object::builtins::{AlignedVec, JsArrayBuffer, JsTypedArray, JsUint8Array};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::string::CodePoint;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};
use encoding_rs::{CoderResult, Decoder, Encoding};

use crate::bindings::{
    called_with_new, define_accessor, get_from_refs, js_str, make_native, native_fn,
    range_error, set_method, store_in_refs, type_error,
};
use crate::blob_bindings::{array_buffer_bytes, typed_array_bytes};
use crate::runtime::{boa_error_to_js, HostState, JsError};

// ---------------------------------------------------------------------------
// Pure core (unit-tested without a Boa runtime)
// ---------------------------------------------------------------------------

/// One USVString scalar: the char to encode (U+FFFD for a lone
/// surrogate) and how many UTF-16 code units it consumed in the
/// source (1 for BMP / lone surrogate, 2 for astral).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UsvScalar {
    pub ch: char,
    pub units: usize,
}

/// UTF-8 encode a USV scalar sequence (the `encode()` core).
pub(crate) fn encode_usv(scalars: &[UsvScalar]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4];
    for s in scalars {
        out.extend_from_slice(s.ch.encode_utf8(&mut buf).as_bytes());
    }
    out
}

/// The `encodeInto()` core: encode into a destination of
/// `dest_len` bytes, stopping at a code-point boundary.
/// Returns `(read_units, bytes)` — `read` in UTF-16 code
/// units, `bytes.len()` is `written`.
pub(crate) fn encode_into_usv(scalars: &[UsvScalar], dest_len: usize) -> (usize, Vec<u8>) {
    let mut read = 0usize;
    let mut out = Vec::new();
    let mut buf = [0u8; 4];
    for s in scalars {
        let encoded = s.ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > dest_len {
            break;
        }
        out.extend_from_slice(encoded.as_bytes());
        read += s.units;
    }
    (read, out)
}

/// The decoder state machine behind one `TextDecoder`
/// instance (spec §7.2): lazy `encoding_rs::Decoder`, kept
/// across streaming calls, reset on flush and on fatal error.
pub(crate) struct DecoderCore {
    pub encoding: &'static Encoding,
    pub fatal: bool,
    pub ignore_bom: bool,
    decoder: Option<Decoder>,
}

impl DecoderCore {
    pub(crate) fn new(encoding: &'static Encoding, fatal: bool, ignore_bom: bool) -> Self {
        DecoderCore {
            encoding,
            fatal,
            ignore_bom,
            decoder: None,
        }
    }

    /// Resolve a label to a decoder core; `None` for an unknown
    /// label or a `replacement`-encoding label (the constructor
    /// throws `RangeError`).
    pub(crate) fn from_label(label: &str, fatal: bool, ignore_bom: bool) -> Option<Self> {
        let encoding = Encoding::for_label_no_replacement(label.as_bytes())?;
        Some(Self::new(encoding, fatal, ignore_bom))
    }

    /// The `encoding` getter value: the encoding's name, ASCII
    /// lowercased (spec §7.2).
    pub(crate) fn encoding_name(&self) -> String {
        self.encoding.name().to_ascii_lowercase()
    }

    fn fresh_decoder(&self) -> Decoder {
        if self.ignore_bom {
            self.encoding.new_decoder_without_bom_handling()
        } else {
            self.encoding.new_decoder_with_bom_removal()
        }
    }

    /// One `decode()` call. `Err(())` is the fatal-mode
    /// `TypeError` (the decoder has already been reset).
    pub(crate) fn decode(&mut self, input: &[u8], stream: bool) -> Result<String, ()> {
        let mut decoder = self.decoder.take().unwrap_or_else(|| self.fresh_decoder());
        let mut out = String::new();
        let mut rest = input;
        let mut replaced = false;
        loop {
            // Reserve enough spare capacity that one call can
            // consume the rest; loop only if the crate still
            // reports OutputFull (defensive — the max-length
            // query should make it unreachable).
            let need = decoder
                .max_utf8_buffer_length(rest.len())
                .unwrap_or(rest.len() * 3 + 8);
            out.reserve(need);
            let (result, read, had_replacements) =
                decoder.decode_to_string(rest, &mut out, !stream);
            replaced |= had_replacements;
            rest = &rest[read..];
            match result {
                CoderResult::InputEmpty => break,
                CoderResult::OutputFull => {
                    if read == 0 && need == 0 {
                        // Cannot make progress; treat as a fatal
                        // decode failure rather than spin.
                        return Err(());
                    }
                }
            }
        }
        if self.fatal && replaced {
            // Spec: throw TypeError AND reset — the partial
            // output is discarded, the next call starts fresh.
            self.decoder = None;
            return Err(());
        }
        // Streaming keeps the decoder; a flush resets it.
        self.decoder = if stream { Some(decoder) } else { None };
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Instance data
// ---------------------------------------------------------------------------

/// `TextEncoder` instance marker (stateless — UTF-8 only).
#[derive(Debug)]
pub(crate) struct TextEncoderData;

unsafe impl Trace for TextEncoderData {
    custom_trace!(this, _mark, {});
}

impl Finalize for TextEncoderData {}

impl JsData for TextEncoderData {}

/// `TextDecoder` instance state. The `RefCell` gives the
/// interior mutability `decode()` needs behind the shared
/// `downcast_ref`; plain Rust data only, so the empty `Trace`
/// impl is sound (the `BlobData` precedent).
pub(crate) struct TextDecoderData {
    pub core: RefCell<DecoderCore>,
}

unsafe impl Trace for TextDecoderData {
    custom_trace!(this, _mark, {});
}

impl Finalize for TextDecoderData {}

impl JsData for TextDecoderData {}

fn this_encoder(this: &BoaValue) -> Result<(), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-TextEncoder object"));
    };
    if obj.downcast_ref::<TextEncoderData>().is_none() {
        return Err(type_error("method called on a non-TextEncoder object"));
    }
    Ok(())
}

fn this_decoder(this: &BoaValue) -> Result<JsObject, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-TextDecoder object"));
    };
    if obj.downcast_ref::<TextDecoderData>().is_none() {
        return Err(type_error("method called on a non-TextDecoder object"));
    }
    Ok(obj)
}

/// WebIDL USVString conversion: ToString, then lone
/// surrogates become U+FFFD. Walks the `JsString` code points
/// directly so `encodeInto` can count UTF-16 code units.
fn arg_usv_string(value: &BoaValue, ctx: &mut Context) -> Result<Vec<UsvScalar>, BoaError> {
    let s = value.to_string(ctx)?;
    Ok(s.code_points()
        .map(|cp| match cp {
            CodePoint::Unicode(ch) => UsvScalar {
                ch,
                units: ch.len_utf16(),
            },
            CodePoint::UnpairedSurrogate(_) => UsvScalar {
                ch: '\u{FFFD}',
                units: 1,
            },
        })
        .collect())
}

/// A boolean member of an options dictionary (WebIDL
/// dictionary + boolean conversion, simplified the way the
/// other bindings read dicts): absent / `undefined` →
/// `default`; present → ToBoolean. A non-object options
/// argument (other than `null` / `undefined`, which read as
/// the empty dictionary) is a `TypeError`.
fn dict_bool(
    options: Option<&BoaValue>,
    name: &str,
    default: bool,
    ctx: &mut Context,
) -> Result<bool, BoaError> {
    let Some(options) = options else {
        return Ok(default);
    };
    if options.is_undefined() || options.is_null() {
        return Ok(default);
    }
    let Some(obj) = options.as_object() else {
        return Err(type_error("options argument is not an object"));
    };
    let value = obj.get(js_string!(name), ctx)?;
    if value.is_undefined() {
        return Ok(default);
    }
    Ok(value.to_boolean())
}

/// Build a `Uint8Array` holding a copy of `bytes` (the
/// intrinsic constructor via `from_array_buffer`, immune to
/// page JS overwriting the global — the crypto fill shape).
fn make_uint8_array(bytes: &[u8], ctx: &mut Context) -> Result<BoaValue, BoaError> {
    let block = AlignedVec::from_iter(0, bytes.iter().copied());
    let buffer = JsArrayBuffer::from_byte_block(block, ctx)?;
    Ok(JsUint8Array::from_array_buffer(buffer, ctx)?.into())
}

// ---------------------------------------------------------------------------
// Prototypes + constructors
// ---------------------------------------------------------------------------

fn build_text_encoder_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "get encoding", 0, state, |this, _args, _state, _ctx| {
        this_encoder(this)?;
        Ok(js_str("utf-8"))
    });
    define_accessor(&proto, "encoding", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "encode", 0, |this, args, _state, ctx| {
        this_encoder(this)?;
        // `encode(optional USVString input = "")`: missing or
        // `undefined` is the empty string; anything else is
        // ToString-converted (so `encode(null)` encodes
        // "null", per WebIDL).
        let scalars = match args.first() {
            None => Vec::new(),
            Some(v) if v.is_undefined() => Vec::new(),
            Some(v) => arg_usv_string(v, ctx)?,
        };
        make_uint8_array(&encode_usv(&scalars), ctx)
    });

    set_method(
        &proto,
        ctx,
        state,
        "encodeInto",
        2,
        |this, args, _state, ctx| {
            this_encoder(this)?;
            let (Some(source), Some(destination)) = (args.first(), args.get(1)) else {
                return Err(type_error("encodeInto requires 2 arguments"));
            };
            let scalars = arg_usv_string(source, ctx)?;
            // WebIDL `Uint8Array destination`: a Uint8ClampedArray
            // or any other view kind is a TypeError.
            let Some(dest_obj) = destination.as_object() else {
                return Err(type_error("encodeInto destination is not a Uint8Array"));
            };
            let Ok(typed) = JsTypedArray::from_object(dest_obj) else {
                return Err(type_error("encodeInto destination is not a Uint8Array"));
            };
            if typed.kind() != Some(TypedArrayKind::Uint8) {
                return Err(type_error("encodeInto destination is not a Uint8Array"));
            }
            let dest_len = typed.byte_length(ctx)?;
            let (read, bytes) = encode_into_usv(&scalars, dest_len);
            let written = bytes.len();
            if written > 0 {
                // Same-kind source view + set_values (the crypto
                // fill write path; `bytes_mut` is pub(crate) in
                // Boa). A detached destination throws TypeError
                // from Boa's `set` — do not mask it.
                let source_view = make_uint8_array(&bytes, ctx)?;
                typed.set_values(source_view, Some(0), ctx)?;
            }
            let result = ObjectInitializer::new(ctx).build();
            let _ = result.set(js_string!("read"), BoaValue::from(read as f64), false, ctx);
            let _ = result.set(
                js_string!("written"),
                BoaValue::from(written as f64),
                false,
                ctx,
            );
            Ok(BoaValue::from(result))
        },
    );

    Ok(proto)
}

fn build_text_decoder_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    let get = native_fn(ctx, "get encoding", 0, state, |this, _args, _state, _ctx| {
        let obj = this_decoder(this)?;
        let name = obj
            .downcast_ref::<TextDecoderData>()
            .expect("brand-checked above")
            .core
            .borrow()
            .encoding_name();
        Ok(js_str(&name))
    });
    define_accessor(&proto, "encoding", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get fatal", 0, state, |this, _args, _state, _ctx| {
        let obj = this_decoder(this)?;
        let fatal = obj
            .downcast_ref::<TextDecoderData>()
            .expect("brand-checked above")
            .core
            .borrow()
            .fatal;
        Ok(BoaValue::from(fatal))
    });
    define_accessor(&proto, "fatal", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get ignoreBOM", 0, state, |this, _args, _state, _ctx| {
        let obj = this_decoder(this)?;
        let ignore_bom = obj
            .downcast_ref::<TextDecoderData>()
            .expect("brand-checked above")
            .core
            .borrow()
            .ignore_bom;
        Ok(BoaValue::from(ignore_bom))
    });
    define_accessor(&proto, "ignoreBOM", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "decode", 0, |this, args, _state, ctx| {
        let obj = this_decoder(this)?;
        // `decode(optional AllowSharedBufferSource input,
        // optional TextDecodeOptions options)`: missing /
        // `undefined` input is the empty byte sequence (a
        // flush when not streaming); `null` or a non-buffer
        // value is a TypeError.
        let input: Vec<u8> = match args.first() {
            None => Vec::new(),
            Some(v) if v.is_undefined() => Vec::new(),
            Some(v) => match array_buffer_bytes(v).or_else(|| typed_array_bytes(v, ctx)) {
                Some(bytes) => bytes,
                None => {
                    return Err(type_error(
                        "decode input is not an ArrayBuffer or ArrayBufferView",
                    ))
                }
            },
        };
        let stream = dict_bool(args.get(1), "stream", false, ctx)?;
        let decoded = obj
            .downcast_ref::<TextDecoderData>()
            .expect("brand-checked above")
            .core
            .borrow_mut()
            .decode(&input, stream);
        match decoded {
            Ok(text) => Ok(js_str(&text)),
            Err(()) => Err(type_error(
                "The encoded data was not valid for the encoding",
            )),
        }
    });

    Ok(proto)
}

fn build_text_encoder_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<boa_engine::object::builtins::JsFunction, JsError> {
    let native = make_native(state, |this, _args, state, ctx| {
        if !called_with_new(this, ctx) {
            return Err(type_error(
                "TextEncoder constructor cannot be invoked without 'new'",
            ));
        }
        // Prototype looked up at call time from refs (M169
        // rule: never capture a JsObject in the closure).
        let proto = match get_from_refs(state, "__text_encoder_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => return Err(type_error("TextEncoder prototype not installed")),
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(TextEncoderData, proto, ctx).build();
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("TextEncoder")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

fn build_text_decoder_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<boa_engine::object::builtins::JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        if !called_with_new(this, ctx) {
            return Err(type_error(
                "TextDecoder constructor cannot be invoked without 'new'",
            ));
        }
        // `constructor(optional DOMString label = "utf-8",
        // optional TextDecoderOptions options = {})`.
        let label = match args.first() {
            None => "utf-8".to_string(),
            Some(v) if v.is_undefined() => "utf-8".to_string(),
            Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
        };
        let fatal = dict_bool(args.get(1), "fatal", false, ctx)?;
        let ignore_bom = dict_bool(args.get(1), "ignoreBOM", false, ctx)?;
        let Some(core) = DecoderCore::from_label(&label, fatal, ignore_bom) else {
            return Err(range_error(format!(
                "The encoding label provided ('{label}') is invalid"
            )));
        };
        let proto = match get_from_refs(state, "__text_decoder_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => return Err(type_error("TextDecoder prototype not installed")),
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            TextDecoderData {
                core: RefCell::new(core),
            },
            proto,
            ctx,
        )
        .build();
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("TextDecoder")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// Install the `TextEncoder` / `TextDecoder` globals. Called
/// from `install_globals` (window) and `install_worker_globals`
/// (worker) — `[Exposed=*]`, one implementation for both
/// scopes (the M172/M175 reuse pattern).
pub(crate) fn install_text_encoding(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let encoder_proto = build_text_encoder_proto(ctx, state)?;
    store_in_refs(
        state,
        "__text_encoder_proto",
        BoaValue::from(encoder_proto.clone()),
        ctx,
    );
    let encoder_ctor = build_text_encoder_constructor(ctx, state, &encoder_proto)?;
    ctx.global_object()
        .set(js_string!("TextEncoder"), encoder_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let decoder_proto = build_text_decoder_proto(ctx, state)?;
    store_in_refs(
        state,
        "__text_decoder_proto",
        BoaValue::from(decoder_proto.clone()),
        ctx,
    );
    let decoder_ctor = build_text_decoder_constructor(ctx, state, &decoder_proto)?;
    ctx.global_object()
        .set(js_string!("TextDecoder"), decoder_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalars(s: &str) -> Vec<UsvScalar> {
        s.chars()
            .map(|ch| UsvScalar {
                ch,
                units: ch.len_utf16(),
            })
            .collect()
    }

    #[test]
    fn encode_utf8_exact() {
        assert_eq!(encode_usv(&scalars("héllo")), "héllo".as_bytes());
        assert_eq!(encode_usv(&scalars("")), Vec::<u8>::new());
        // Emoji: 4-byte UTF-8, 2 UTF-16 units.
        assert_eq!(encode_usv(&scalars("\u{1F600}")), vec![0xF0, 0x9F, 0x98, 0x80]);
        // A lone surrogate has already become U+FFFD at the
        // USVString step: EF BF BD.
        let lone = [UsvScalar {
            ch: '\u{FFFD}',
            units: 1,
        }];
        assert_eq!(encode_usv(&lone), vec![0xEF, 0xBF, 0xBD]);
    }

    #[test]
    fn encode_into_boundary() {
        // "aé😀b": units 1+1+2+1, bytes 1+2+4+1.
        let s = scalars("aé\u{1F600}b");
        assert_eq!(encode_into_usv(&s, 8), (5, "aé\u{1F600}b".as_bytes().to_vec()));
        // Destination 6: the emoji (4 bytes) does not fit
        // after "aé" (3 bytes) — stop at the boundary.
        assert_eq!(encode_into_usv(&s, 6), (2, "aé".as_bytes().to_vec()));
        // Destination 7: exactly fits through the emoji.
        assert_eq!(encode_into_usv(&s, 7), (4, "aé\u{1F600}".as_bytes().to_vec()));
        assert_eq!(encode_into_usv(&s, 0), (0, Vec::<u8>::new()));
        assert_eq!(encode_into_usv(&s, 1), (1, b"a".to_vec()));
    }

    #[test]
    fn label_resolution() {
        assert!(DecoderCore::from_label("bogus-label", false, false).is_none());
        assert!(DecoderCore::from_label("replacement", false, false).is_none());
        assert!(DecoderCore::from_label("csiso2022kr", false, false).is_none());
        let name = |label: &str| {
            DecoderCore::from_label(label, false, false)
                .unwrap()
                .encoding_name()
        };
        assert_eq!(name("utf-8"), "utf-8");
        assert_eq!(name("utf8"), "utf-8");
        assert_eq!(name(" UTF-8 "), "utf-8");
        assert_eq!(name("latin1"), "windows-1252");
        assert_eq!(name("iso-8859-1"), "windows-1252");
        assert_eq!(name("sjis"), "shift_jis");
        assert_eq!(name("shift_jis"), "shift_jis");
        assert_eq!(name("utf-16"), "utf-16le");
        assert_eq!(name("x-user-defined"), "x-user-defined");
    }

    #[test]
    fn decode_legacy_and_bom() {
        // windows-1252 curly quotes, not Latin-1 controls.
        let mut d = DecoderCore::from_label("windows-1252", false, false).unwrap();
        assert_eq!(d.decode(&[0x93, b'h', b'i', 0x94], false).unwrap(), "\u{201C}hi\u{201D}");
        // Shift_JIS: 0x82A0 = あ.
        let mut d = DecoderCore::from_label("shift_jis", false, false).unwrap();
        assert_eq!(d.decode(&[0x82, 0xA0], false).unwrap(), "あ");
        // UTF-8 BOM stripped by default, kept with ignoreBOM.
        let mut d = DecoderCore::from_label("utf-8", false, false).unwrap();
        assert_eq!(d.decode(&[0xEF, 0xBB, 0xBF, b'a'], false).unwrap(), "a");
        let mut d = DecoderCore::from_label("utf-8", false, true).unwrap();
        assert_eq!(d.decode(&[0xEF, 0xBB, 0xBF, b'a'], false).unwrap(), "\u{FEFF}a");
        // UTF-16LE with BOM; UTF-16BE without.
        let mut d = DecoderCore::from_label("utf-16le", false, false).unwrap();
        assert_eq!(d.decode(&[0xFF, 0xFE, b'a', 0x00], false).unwrap(), "a");
        let mut d = DecoderCore::from_label("utf-16be", false, false).unwrap();
        assert_eq!(d.decode(&[0x00, b'a'], false).unwrap(), "a");
    }

    #[test]
    fn decode_fatal_stream_reset() {
        // Fatal: invalid UTF-8 errors, then the decoder is
        // reset and valid input decodes cleanly.
        let mut d = DecoderCore::from_label("utf-8", true, false).unwrap();
        assert!(d.decode(&[0xFF], false).is_err());
        assert_eq!(d.decode("ok".as_bytes(), false).unwrap(), "ok");
        // Non-fatal: U+FFFD replacement.
        let mut d = DecoderCore::from_label("utf-8", false, false).unwrap();
        assert_eq!(d.decode(&[b'a', 0xFF, b'b'], false).unwrap(), "a\u{FFFD}b");
        // Streaming split mid-sequence: é = C3 A9.
        let mut d = DecoderCore::from_label("utf-8", false, false).unwrap();
        assert_eq!(d.decode(&[0xC3], true).unwrap(), "");
        assert_eq!(d.decode(&[0xA9], false).unwrap(), "é");
        // After the flush the decoder reset: a lone trailing
        // byte is a fresh incomplete sequence, replaced.
        assert_eq!(d.decode(&[0xC3], false).unwrap(), "\u{FFFD}");
        // Fatal streaming error also resets.
        let mut d = DecoderCore::from_label("utf-8", true, false).unwrap();
        assert_eq!(d.decode(&[0xC3], true).unwrap(), "");
        assert!(d.decode(&[0x28], true).is_err());
        assert_eq!(d.decode("ok".as_bytes(), false).unwrap(), "ok");
    }
}
