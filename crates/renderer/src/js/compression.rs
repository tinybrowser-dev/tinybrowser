use compression_codecs::brotli::params::EncoderParams;
use compression_codecs::core::Level;
use compression_codecs::core::util::{PartialBuffer, WriteBuffer};
use compression_codecs::{
    BrotliDecoder, BrotliEncoder, DecodeV2, DeflateDecoder, DeflateEncoder, EncodeV2, GzipDecoder,
    GzipEncoder, ZlibDecoder, ZlibEncoder,
};
use rquickjs::class::Trace;
use rquickjs::{Class, Ctx, Exception, Result, TypedArray};

const OUTPUT_CHUNK: usize = 64 * 1024;
const BROTLI_QUALITY: Level = Level::Precise(5);

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let host = super::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        host,
        ctx,
        [
            ("__tbCompressor", 1, wrap_compressor),
            ("__tbDecompressor", 1, wrap_decompressor),
            ("__tbCodecWrite", 2, wrap_codec_write),
            ("__tbCodecRead", 2, wrap_codec_read),
        ],
    );
    Ok(())
}

enum Direction {
    Compress(Box<dyn EncodeV2>),
    Decompress(Box<dyn DecodeV2>),
}

// https://compression.spec.whatwg.org/#supported-formats
#[derive(Trace, rquickjs::JsLifetime)]
#[rquickjs::class(rename = "Codec")]
pub(crate) struct Codec {
    #[qjs(skip_trace)]
    direction: Direction,
    #[qjs(skip_trace)]
    input: Vec<u8>,
    consumed: usize,
    output_pending: bool,
    ended: bool,
}

enum CodecError {
    Corrupt,
    Trailing,
    Truncated,
}

impl CodecError {
    fn message(&self) -> &'static str {
        match self {
            Self::Corrupt => "The compressed data was not valid",
            Self::Trailing => "Junk found after end of compressed data",
            Self::Truncated => "Compressed input was truncated",
        }
    }
}

impl Codec {
    fn new(direction: Direction) -> Self {
        Self {
            direction,
            input: Vec::new(),
            consumed: 0,
            output_pending: false,
            ended: false,
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.input.drain(..self.consumed);
        self.consumed = 0;
        self.input.extend_from_slice(bytes);
    }

    fn read(&mut self, finish: bool) -> std::result::Result<Vec<u8>, CodecError> {
        let mut bytes = vec![0; OUTPUT_CHUNK];
        let mut output = WriteBuffer::new_initialized(&mut bytes);
        let mut input = PartialBuffer::new(self.input.get(self.consumed..).unwrap_or_default());
        let result = match &mut self.direction {
            Direction::Compress(encoder) => compress(
                encoder.as_mut(),
                &mut input,
                &mut output,
                finish,
                &mut self.ended,
            ),
            Direction::Decompress(decoder) => decompress(
                decoder.as_mut(),
                &mut input,
                &mut output,
                finish,
                &mut self.ended,
                self.output_pending,
            ),
        };
        self.consumed += input.written_len();
        self.output_pending = output.has_no_spare_space();
        let written = output.written_len();
        match result {
            Err(CodecError::Trailing) if written > 0 => {}
            Err(error) => return Err(error),
            Ok(()) => {}
        }
        bytes.truncate(written);
        Ok(bytes)
    }
}

fn compress(
    encoder: &mut dyn EncodeV2,
    input: &mut PartialBuffer<&[u8]>,
    output: &mut WriteBuffer<'_>,
    finish: bool,
    ended: &mut bool,
) -> std::result::Result<(), CodecError> {
    while !input.unwritten().is_empty() && !output.has_no_spare_space() {
        encoder
            .encode(input, output)
            .map_err(|_| CodecError::Corrupt)?;
    }
    while finish && !*ended && !output.has_no_spare_space() {
        *ended = encoder.finish(output).map_err(|_| CodecError::Corrupt)?;
    }
    Ok(())
}

fn decompress(
    decoder: &mut dyn DecodeV2,
    input: &mut PartialBuffer<&[u8]>,
    output: &mut WriteBuffer<'_>,
    finish: bool,
    ended: &mut bool,
    output_pending: bool,
) -> std::result::Result<(), CodecError> {
    if output_pending && !*ended {
        decoder.flush(output).map_err(|_| CodecError::Corrupt)?;
    }
    while !input.unwritten().is_empty() && !output.has_no_spare_space() {
        if *ended {
            return Err(CodecError::Trailing);
        }
        *ended = decoder
            .decode(input, output)
            .map_err(|_| CodecError::Corrupt)?;
    }
    if finish && !*ended && !output.has_no_spare_space() {
        *ended = decoder.finish(output).map_err(|_| CodecError::Truncated)?;
        if !*ended && !output.has_no_spare_space() {
            return Err(CodecError::Truncated);
        }
    }
    Ok(())
}

// https://compression.spec.whatwg.org/#dom-compressionstream-compressionstream
fn compressor(ctx: Ctx<'_>, format: String) -> Result<Class<'_, Codec>> {
    let encoder: Box<dyn EncodeV2> = match format.as_str() {
        "brotli" => Box::new(BrotliEncoder::new(
            EncoderParams::default().quality(BROTLI_QUALITY),
        )),
        "deflate" => Box::new(ZlibEncoder::new(Level::Default.into())),
        "deflate-raw" => Box::new(DeflateEncoder::new(Level::Default.into())),
        "gzip" => Box::new(GzipEncoder::new(Level::Default.into())),
        _ => return Err(unsupported(&ctx, &format)),
    };
    Class::instance(ctx, Codec::new(Direction::Compress(encoder)))
}

// https://compression.spec.whatwg.org/#dom-decompressionstream-decompressionstream
fn decompressor(ctx: Ctx<'_>, format: String) -> Result<Class<'_, Codec>> {
    let decoder: Box<dyn DecodeV2> = match format.as_str() {
        "brotli" => Box::new(BrotliDecoder::new()),
        "deflate" => Box::new(ZlibDecoder::new()),
        "deflate-raw" => Box::new(DeflateDecoder::new()),
        "gzip" => Box::new(GzipDecoder::new()),
        _ => return Err(unsupported(&ctx, &format)),
    };
    Class::instance(ctx, Codec::new(Direction::Decompress(decoder)))
}

fn unsupported(ctx: &Ctx<'_>, format: &str) -> rquickjs::Error {
    Exception::throw_type(ctx, &format!("Unsupported compression format: {format}"))
}

fn codec_write(codec: Class<'_, Codec>, chunk: TypedArray<'_, u8>) {
    codec
        .borrow_mut()
        .write(&super::bindings::buffer_source_copy(&chunk));
}

fn codec_read<'js>(
    ctx: Ctx<'js>,
    codec: Class<'js, Codec>,
    finish: bool,
) -> Result<Option<TypedArray<'js, u8>>> {
    let bytes = codec
        .borrow_mut()
        .read(finish)
        .map_err(|error| Exception::throw_type(&ctx, error.message()))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    TypedArray::new(ctx, bytes).map(Some)
}

crate::js::host_fn::host_fn!(wrap_compressor = compressor(ctx, format: String) -> try Class<'js, Codec>);
crate::js::host_fn::host_fn!(wrap_decompressor = decompressor(ctx, format: String) -> try Class<'js, Codec>);
crate::js::host_fn::host_fn!(wrap_codec_write = codec_write(codec: Class<'js, Codec>, chunk: TypedArray<'js, u8>) -> ());
crate::js::host_fn::host_fn!(wrap_codec_read = codec_read(ctx, codec: Class<'js, Codec>, finish: bool) -> try Option<TypedArray<'js, u8>>);
