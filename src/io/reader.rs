use super::{
    ConsoleFields, ConsoleTrack, Layout, MAX_STRING_LENGTH, MAX_TRACKS, MAX_TRANSFORMS_PER_TRACK,
    MAX_UNCOMPRESSED_SIZE, POPCAP_ZLIB_MAGIC, ReanimFormat,
};
use crate::error::ReanimError;
use crate::types::{Reanim, ReanimTrack, ReanimTransform, ReanimVersion};
use byteorder::{BE, ByteOrder, LE, ReadBytesExt};
use flate2::read::ZlibDecoder;
use std::borrow::Cow;
use std::io::{ErrorKind, Read};
use std::sync::Arc;

fn checked_len(kind: &'static str, value: i32, max: usize) -> Result<usize, ReanimError> {
    let value = usize::try_from(value).map_err(|_| ReanimError::InvalidLength {
        kind,
        value: i64::from(value),
    })?;
    if value > max {
        return Err(ReanimError::LimitExceeded { kind, value, max });
    }
    Ok(value)
}

fn take<'a>(reader: &mut &'a [u8], count: usize) -> Result<&'a [u8], ReanimError> {
    reader
        .split_off(..count)
        .ok_or_else(|| std::io::Error::from(ErrorKind::UnexpectedEof).into())
}

fn read_string<B: ByteOrder>(reader: &mut &[u8]) -> Result<String, ReanimError> {
    let len = checked_len("string", reader.read_i32::<B>()?, MAX_STRING_LENGTH)?;
    let value =
        std::str::from_utf8(take(reader, len)?).map_err(|_| ReanimError::StringDecodeError)?;
    Ok(value.trim_end_matches('\0').to_owned())
}

#[derive(Clone, Copy, PartialEq)]
enum Wrapper {
    Raw,
    Standard,
    Wide,
    Console,
}

fn unwrap_payload(data: &[u8]) -> Result<(Cow<'_, [u8]>, Wrapper), ReanimError> {
    let (wrapper, size, offset) = if data.starts_with(&POPCAP_ZLIB_MAGIC.to_be_bytes()) {
        (
            Wrapper::Console,
            BE::read_u32(data.get(4..8).ok_or(ReanimError::InvalidContainer)?),
            8,
        )
    } else if data.starts_with(&POPCAP_ZLIB_MAGIC.to_le_bytes()) {
        if data.len() < 8 {
            return Err(ReanimError::InvalidContainer);
        }
        let size = LE::read_u32(&data[4..]);
        if size == 0 {
            if data.len() < 16 || data[12..16] != [0; 4] {
                return Err(ReanimError::InvalidContainer);
            }
            (Wrapper::Wide, LE::read_u32(&data[8..]), 16)
        } else {
            (Wrapper::Standard, size, 8)
        }
    } else {
        return Ok((Cow::Borrowed(data), Wrapper::Raw));
    };

    let declared = size as usize;
    if declared > MAX_UNCOMPRESSED_SIZE {
        return Err(ReanimError::LimitExceeded {
            kind: "uncompressed payload",
            value: declared,
            max: MAX_UNCOMPRESSED_SIZE,
        });
    }
    let mut payload = Vec::with_capacity(declared.min(16 * 1024 * 1024));
    ZlibDecoder::new(&data[offset..])
        .take(declared as u64 + 1)
        .read_to_end(&mut payload)?;
    if payload.len() != declared {
        return Err(ReanimError::SizeMismatch {
            expected: declared,
            actual: payload.len(),
        });
    }
    Ok((Cow::Owned(payload), wrapper))
}

fn read_optional_f32<B: ByteOrder>(reader: &mut &[u8]) -> Result<Option<f32>, ReanimError> {
    let value = reader.read_f32::<B>()?;
    Ok((value != -10_000.0).then_some(value))
}

fn read_payload<B: ByteOrder>(
    mut reader: &[u8],
    format: &mut ReanimFormat,
    preserve: bool,
) -> Result<Reanim, ReanimError> {
    let layout = Layout::for_version(format.version);
    let prefix = take(&mut reader, if layout.wide { 12 } else { 8 })?;
    let track_count = checked_len("track", reader.read_i32::<B>()?, MAX_TRACKS)?;
    let fps = reader.read_f32::<B>()?;
    take(&mut reader, if layout.wide { 8 } else { 4 })?;
    let actual = reader.read_u32::<B>()?;
    if actual != layout.track_size {
        return Err(ReanimError::InvalidMagic(layout.track_size, actual));
    }

    // Validate the complete table before allocating any tracks or frames.
    let headers = take(&mut reader, track_count * layout.track_size as usize)?;
    let mut tracks = Vec::with_capacity(track_count);
    let mut console =
        (preserve && format.version == ReanimVersion::Console).then(|| ConsoleFields {
            prefix: prefix.try_into().expect("console prefix"),
            tracks: Vec::with_capacity(track_count),
        });
    for record in headers.chunks_exact(layout.track_size as usize) {
        let count = checked_len(
            "transform",
            B::read_i32(&record[layout.track_prefix()..]),
            MAX_TRANSFORMS_PER_TRACK,
        )?;
        let name = read_string::<B>(&mut reader)?;
        if reader.read_u32::<B>()? != layout.transform_size {
            return Err(ReanimError::InvalidTrack);
        }
        let mut raw = take(&mut reader, count * layout.transform_size as usize)?;
        let mut transforms = Vec::with_capacity(count);
        let mut extra = console.as_ref().map(|_| ConsoleTrack {
            prefix: record[..8].try_into().expect("console track prefix"),
            transforms: Vec::with_capacity(count),
        });

        for _ in 0..count {
            let mut transform = ReanimTransform {
                x: read_optional_f32::<B>(&mut raw)?,
                y: read_optional_f32::<B>(&mut raw)?,
                kx: read_optional_f32::<B>(&mut raw)?,
                ky: read_optional_f32::<B>(&mut raw)?,
                sx: read_optional_f32::<B>(&mut raw)?,
                sy: read_optional_f32::<B>(&mut raw)?,
                f: read_optional_f32::<B>(&mut raw)?,
                a: read_optional_f32::<B>(&mut raw)?,
                ..Default::default()
            };
            let reserved = take(&mut raw, layout.transform_size as usize - 32)?;
            if let Some(extra) = &mut extra {
                extra
                    .transforms
                    .push(reserved.try_into().expect("console transform words"));
            }
            transform.i = if layout.numeric_image {
                let id = reader.read_i32::<B>()?;
                (id != -1).then(|| id.to_string())
            } else {
                let image = read_string::<B>(&mut reader)?;
                (!image.is_empty()).then_some(image)
            };
            let font = read_string::<B>(&mut reader)?;
            transform.font = (!font.is_empty()).then_some(font);
            let text = read_string::<B>(&mut reader)?;
            transform.text = (!text.is_empty()).then_some(text);
            transforms.push(transform);
        }
        if let (Some(fields), Some(extra)) = (&mut console, extra) {
            fields.tracks.push(extra);
        }
        tracks.push(ReanimTrack { name, transforms });
    }
    if format.version == ReanimVersion::Console && !reader.is_empty() {
        return Err(ReanimError::InvalidContainer);
    }
    format.console = console.map(Arc::new);
    Ok(Reanim {
        do_scale: None,
        fps,
        tracks,
    })
}

fn decode_inner(
    bytes: &[u8],
    requested: Option<ReanimVersion>,
    preserve: bool,
) -> Result<(Reanim, ReanimFormat), ReanimError> {
    let (data, wrapper) = unwrap_payload(bytes)?;
    // The first word can be zero. The fixed record size distinguishes the
    // two byte orders even for a document without tracks.
    let version = match requested {
        Some(version) => version,
        None => match data.get(20..24) {
            Some([0, 0, 0, 12]) => ReanimVersion::Console,
            Some([12, 0, 0, 0]) => ReanimVersion::PC,
            Some([16, 0, 0, 0]) => ReanimVersion::Phone32,
            _ if data.get(28..32) == Some(&32_u32.to_le_bytes()) => ReanimVersion::Phone64,
            _ => return Err(ReanimError::InvalidVariant),
        },
    };
    let expected = match version {
        ReanimVersion::Console => Wrapper::Console,
        ReanimVersion::Phone64 => Wrapper::Wide,
        _ => Wrapper::Standard,
    };
    if wrapper != Wrapper::Raw && wrapper != expected {
        return Err(ReanimError::InvalidContainer);
    }
    let mut format = ReanimFormat::new(version).with_compression(wrapper != Wrapper::Raw);
    let animation = if version == ReanimVersion::Console {
        read_payload::<BE>(&data, &mut format, preserve)?
    } else {
        read_payload::<LE>(&data, &mut format, preserve)?
    };
    Ok((animation, format))
}

/// Decode a PC REANIM payload or PopCap zlib container.
pub fn decode_pc(data: &[u8]) -> Result<Reanim, ReanimError> {
    decode_inner(data, Some(ReanimVersion::PC), false).map(|v| v.0)
}

/// Decode a 32-bit mobile REANIM payload or PopCap zlib container.
pub fn decode_phone32(data: &[u8]) -> Result<Reanim, ReanimError> {
    decode_inner(data, Some(ReanimVersion::Phone32), false).map(|v| v.0)
}

/// Decode a 64-bit mobile REANIM payload or PopCap zlib container.
pub fn decode_phone64(data: &[u8]) -> Result<Reanim, ReanimError> {
    decode_inner(data, Some(ReanimVersion::Phone64), false).map(|v| v.0)
}

/// Decode a big-endian PS3 or Xbox 360 REANIM, raw or zlib-wrapped.
pub fn decode_console(data: &[u8]) -> Result<Reanim, ReanimError> {
    decode_inner(data, Some(ReanimVersion::Console), false).map(|v| v.0)
}

/// Detect the compiled layout and retain the original wrapper for re-encoding.
pub fn decode_with_format(data: &[u8]) -> Result<(Reanim, ReanimFormat), ReanimError> {
    decode_inner(data, None, true)
}

/// Decode REANIM data and return the detected compiled layout.
pub fn decode_with_version(data: &[u8]) -> Result<(Reanim, ReanimVersion), ReanimError> {
    decode_inner(data, None, false).map(|(animation, format)| (animation, format.version))
}

/// Decode REANIM data and automatically detect its compiled layout.
pub fn decode(data: &[u8]) -> Result<Reanim, ReanimError> {
    decode_with_version(data).map(|(animation, _)| animation)
}
