use std::io::Read;

use flate2::read::ZlibDecoder;
use reanim_codec::{
    Reanim, ReanimFormat, ReanimTrack, ReanimTransform, ReanimVersion, decode, decode_console,
    decode_pc, decode_with_format, decode_with_version, decode_xml, encode, encode_with_format,
    encode_xml,
};

fn put_text(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&(value.len() as u32).to_be_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

// Build an independent fixture with nonzero reserved words. Decoding it
// with the wrong byte order would report 16,777,216 tracks.
fn console_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [0, 0x1234, 1, 24_f32.to_bits(), 0, 12, 1, 2, 1] {
        bytes.extend_from_slice(&word.to_be_bytes());
    }
    put_text(&mut bytes, "root");
    bytes.extend_from_slice(&44_u32.to_be_bytes());
    for n in [4.5_f32, -1.5, -10000., 0., 1., 0.75, -1., 1.] {
        bytes.extend_from_slice(&n.to_be_bytes());
    }
    bytes.extend_from_slice(&[0x77; 12]);
    put_text(&mut bytes, "IMAGE_TEST");
    put_text(&mut bytes, "");
    put_text(&mut bytes, "文字");
    bytes
}

#[test]
fn console_records_survive_edits_and_resizing() {
    let raw = console_bytes();
    assert!(decode_pc(&raw).is_err());
    let (mut doc, format) = decode_with_format(&raw).unwrap();
    assert_eq!(format.version(), ReanimVersion::Console);
    assert!(!format.is_compressed());
    assert_eq!(doc.fps, 24.);
    let frame = &doc.tracks[0].transforms[0];
    assert_eq!(frame.kx, None);
    assert_eq!(frame.y, Some(-1.5));
    assert_eq!(frame.text.as_deref(), Some("文字"));
    assert_eq!(frame.i.as_deref(), Some("IMAGE_TEST"));
    assert_eq!(encode_with_format(&doc, &format).unwrap(), raw);

    doc.fps = 10.5;
    let mut expected = raw;
    expected[12..16].copy_from_slice(&10.5_f32.to_be_bytes());
    assert_eq!(encode_with_format(&doc, &format).unwrap(), expected);
    doc.tracks[0].transforms.push(ReanimTransform::default());
    doc.tracks.push(ReanimTrack::default());
    let saved = encode_with_format(&doc, &format).unwrap();
    assert_eq!(decode_console(&saved).unwrap(), doc);
}

#[test]
fn console_wrappers_are_big_endian_and_stay_wrapped() {
    let document = decode(&console_bytes()).unwrap();
    let format = ReanimFormat::new(ReanimVersion::Console).with_compression(true);
    let mut bytes = encode_with_format(&document, &format).unwrap();
    assert_eq!(&bytes[..4], &[0xde, 0xad, 0xfe, 0xd4]);
    let mut raw = Vec::new();
    ZlibDecoder::new(&bytes[8..]).read_to_end(&mut raw).unwrap();
    assert_eq!(bytes[4..8], (raw.len() as u32).to_be_bytes());
    assert_eq!(raw[..4], 0x4c12_ec23_u32.to_be_bytes());
    let (decoded, detected) = decode_with_format(&bytes).unwrap();
    assert_eq!(decoded, document);
    assert!(detected.is_compressed());
    let saved = encode_with_format(&decoded, &detected).unwrap();
    assert_eq!(
        decode_with_version(&saved).unwrap().1,
        ReanimVersion::Console
    );
    assert_eq!(saved[..8], bytes[..8]);

    bytes[4..8].copy_from_slice(&42_u32.to_be_bytes());
    assert!(decode(&bytes).is_err());
    bytes[..4].reverse();
    assert!(decode(&bytes).is_err());
}

#[test]
fn detects_empty_raw_and_wrapped_layouts() {
    for version in [
        ReanimVersion::PC,
        ReanimVersion::Phone32,
        ReanimVersion::Phone64,
        ReanimVersion::Console,
    ] {
        for compressed in [false, true] {
            let format = ReanimFormat::new(version).with_compression(compressed);
            let raw = encode_with_format(&Reanim::default(), &format).unwrap();
            let (_, detected) = decode_with_format(&raw).unwrap();
            assert_eq!(detected.version(), version);
            assert_eq!(detected.is_compressed(), compressed);
        }
    }
    assert_eq!(
        encode(&Reanim::default(), ReanimVersion::Console)
            .unwrap()
            .len(),
        24
    );
}

#[test]
fn rejects_incomplete_or_inconsistent_console_records() {
    let bytes = console_bytes();
    for n in 0..bytes.len() {
        assert!(decode(&bytes[..n]).is_err(), "size {n}");
    }
    for offset in [8, 20, 32, 36, 44] {
        let mut bad = bytes.clone();
        bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(decode(&bad).is_err(), "offset {offset}");
    }
}

#[test]
fn reads_and_writes_rootless_reanim_xml() {
    let source = "\u{feff}<fps>10.5</fps>\r\n<doScale>1</doScale><track><name>A&amp;B</name>\n\
        <t/><t><i>IMAGE_A&_B</i><x>-4.25</x><font>Test</font>\
        <text>  a &lt; b &amp; &#x4e2d;  </text></t><t><i></i></t></track>";
    let mut doc = decode_xml(source).unwrap();
    assert_eq!(doc.fps, 10.5);
    assert_eq!(doc.do_scale, Some(1));
    assert_eq!(doc.tracks[0].name, "A&B");
    let frames = &mut doc.tracks[0].transforms;
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0], ReanimTransform::default());
    assert_eq!(frames[1].text.as_deref(), Some("  a < b & 中  "));
    assert_eq!(frames[1].i.as_deref(), Some("IMAGE_A&_B"));
    assert_eq!(frames[2].i, None);
    frames[2].resource2 = Some("<custom>".into());
    assert_eq!(decode_xml(&encode_xml(&doc).unwrap()).unwrap(), doc);

    let animation = decode_console(&console_bytes()).unwrap();
    assert_eq!(
        decode_xml(&encode_xml(&animation).unwrap()).unwrap(),
        animation
    );
    for bad in [
        "",
        "<fps>bad</fps>",
        "<fps>24</fps><track>",
        "<fps>24</fps><t/>",
        "<fps>24</fps><track><t><y>NaN</y></t></track>",
        "<!DOCTYPE doc><fps>24</fps>",
    ] {
        assert!(decode_xml(bad).is_err());
    }
}
