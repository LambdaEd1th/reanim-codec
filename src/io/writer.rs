use super::{
    Layout, MAX_STRING_LENGTH, MAX_TRACKS, MAX_TRANSFORMS_PER_TRACK, MAX_UNCOMPRESSED_SIZE,
    POPCAP_ZLIB_MAGIC, ReanimFormat,
};
use crate::error::ReanimError;
use crate::types::{Reanim, ReanimVersion};
use byteorder::{BE, ByteOrder, LE, WriteBytesExt};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

fn encode_len(kind: &'static str, value: usize, max: usize) -> Result<i32, ReanimError> {
    if value > max {
        return Err(ReanimError::LimitExceeded { kind, value, max });
    }
    i32::try_from(value).map_err(|_| ReanimError::LengthOverflow { kind, value })
}

fn write_string<B: ByteOrder>(writer: &mut Vec<u8>, s: &str) -> Result<(), ReanimError> {
    writer.write_i32::<B>(encode_len("string", s.len(), MAX_STRING_LENGTH)?)?;
    writer.extend_from_slice(s.as_bytes());
    Ok(())
}

/// Encode a compiled REANIM using the default wrapper for the target layout.
pub fn encode(reanim: &Reanim, version: ReanimVersion) -> Result<Vec<u8>, ReanimError> {
    encode_with_format(reanim, &ReanimFormat::new(version))
}

/// Rebuild a raw or zlib-wrapped REANIM using the supplied file format.
pub fn encode_with_format(reanim: &Reanim, format: &ReanimFormat) -> Result<Vec<u8>, ReanimError> {
    if format.version == ReanimVersion::Console {
        write_payload::<BE>(reanim, format)
    } else {
        write_payload::<LE>(reanim, format)
    }
}

fn write_payload<B: ByteOrder>(
    reanim: &Reanim,
    format: &ReanimFormat,
) -> Result<Vec<u8>, ReanimError> {
    let layout = Layout::for_version(format.version);
    let mut buf = Vec::new();
    let fields = format
        .console
        .as_ref()
        .filter(|f| f.tracks.len() == reanim.tracks.len());
    if let Some(fields) = fields {
        buf.extend_from_slice(&fields.prefix);
    } else {
        let signature = match format.version {
            ReanimVersion::PC => -1282165568,
            ReanimVersion::Phone32 => -14326347,
            ReanimVersion::Phone64 => -1069095568,
            ReanimVersion::Console if format.compressed => 0x4C12_EC23,
            ReanimVersion::Console => 0,
        };
        buf.write_i32::<B>(signature)?;
        buf.resize(if layout.wide { 12 } else { 8 }, 0);
    }
    buf.write_i32::<B>(encode_len("track", reanim.tracks.len(), MAX_TRACKS)?)?;
    buf.write_f32::<B>(reanim.fps)?;
    buf.resize(buf.len() + if layout.wide { 8 } else { 4 }, 0);
    buf.write_u32::<B>(layout.track_size)?;

    let original = |i: usize| {
        fields
            .map(|f| &f.tracks[i])
            .filter(|track| track.transforms.len() == reanim.tracks[i].transforms.len())
    };
    for (index, track) in reanim.tracks.iter().enumerate() {
        if let Some(track) = original(index) {
            buf.extend_from_slice(&track.prefix);
        } else {
            buf.resize(buf.len() + layout.track_prefix(), 0);
        }
        buf.write_i32::<B>(encode_len(
            "transform",
            track.transforms.len(),
            MAX_TRANSFORMS_PER_TRACK,
        )?)?;
        if layout.wide {
            buf.write_u32::<B>(0)?;
        }
    }
    for (index, track) in reanim.tracks.iter().enumerate() {
        write_string::<B>(&mut buf, &track.name)?;
        buf.write_u32::<B>(layout.transform_size)?;
        let extra = original(index);
        for (frame, t) in track.transforms.iter().enumerate() {
            for value in [t.x, t.y, t.kx, t.ky, t.sx, t.sy, t.f, t.a] {
                buf.write_f32::<B>(value.unwrap_or(-10_000.0))?;
            }
            if let Some(extra) = extra {
                buf.extend_from_slice(&extra.transforms[frame]);
            } else {
                buf.resize(buf.len() + layout.transform_size as usize - 32, 0);
            }
        }
        for t in &track.transforms {
            if layout.numeric_image {
                let id = t.i.as_ref().and_then(|s| s.parse().ok()).unwrap_or(-1);
                buf.write_i32::<B>(id)?;
            } else {
                write_string::<B>(&mut buf, t.i.as_deref().unwrap_or(""))?;
            }
            write_string::<B>(&mut buf, t.font.as_deref().unwrap_or(""))?;
            write_string::<B>(&mut buf, t.text.as_deref().unwrap_or(""))?;
        }
    }
    if !format.compressed {
        return Ok(buf);
    }
    let mut out = Vec::new();
    out.write_u32::<B>(POPCAP_ZLIB_MAGIC)?;
    if layout.wide {
        out.write_u32::<B>(0)?;
    }
    out.write_i32::<B>(encode_len(
        "uncompressed payload",
        buf.len(),
        MAX_UNCOMPRESSED_SIZE,
    )?)?;
    if layout.wide {
        out.write_u32::<B>(0)?;
    }
    let mut encoder = ZlibEncoder::new(out, Compression::default());
    encoder.write_all(&buf)?;
    Ok(encoder.finish()?)
}
