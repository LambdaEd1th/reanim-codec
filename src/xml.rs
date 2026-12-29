//! PopCap .reanim sources contain adjacent fps and track elements without a root.
use crate::io::{MAX_TRACKS, MAX_TRANSFORMS_PER_TRACK};
use crate::{Reanim, ReanimError, ReanimTrack, ReanimTransform};
use quick_xml::Reader;
use quick_xml::escape::{partial_escape, resolve_xml_entity};
use quick_xml::events::Event;
use std::fmt::Write;

fn text(reader: &mut Reader<&[u8]>) -> Result<String, ReanimError> {
    let mut value = String::new();
    loop {
        match reader.read_event()? {
            Event::Text(s) => value.push_str(s.as_ref()),
            Event::CData(s) => value.push_str(s.as_ref()),
            Event::GeneralRef(r) => {
                if let Some(c) = r.resolve_char_ref()? {
                    value.push(c);
                } else if let Some(s) = resolve_xml_entity(r.as_ref()) {
                    value.push_str(s);
                } else {
                    return Err(ReanimError::Xml(format!("unknown entity &{};", r.as_ref())));
                }
            }
            Event::End(_) => return Ok(value),
            Event::Comment(_) => {}
            _ => return Err(ReanimError::Xml("expected text and closing tag".into())),
        }
    }
}

fn number(tag: &str, value: &str) -> Result<f32, ReanimError> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| ReanimError::Xml(format!("invalid number in <{tag}>")))
}

fn set_field(t: &mut ReanimTransform, tag: &str, value: String) -> Result<(), ReanimError> {
    match tag {
        "x" => t.x = Some(number(tag, &value)?),
        "y" => t.y = Some(number(tag, &value)?),
        "kx" => t.kx = Some(number(tag, &value)?),
        "ky" => t.ky = Some(number(tag, &value)?),
        "sx" => t.sx = Some(number(tag, &value)?),
        "sy" => t.sy = Some(number(tag, &value)?),
        "f" => t.f = Some(number(tag, &value)?),
        "a" => t.a = Some(number(tag, &value)?),
        "i" => t.i = (!value.is_empty()).then_some(value),
        "resource" => t.resource = Some(value),
        "i2" => t.i2 = Some(value),
        "resource2" => t.resource2 = Some(value),
        "font" => t.font = Some(value),
        "text" => t.text = Some(value),
        _ => {
            return Err(ReanimError::Xml(format!(
                "unexpected transform field <{tag}>"
            )));
        }
    }
    Ok(())
}

/// Read UTF-8 PopCap source, including empty frames and the bare ampersands
/// found in localized console credits.
pub fn decode_xml(source: &str) -> Result<Reanim, ReanimError> {
    let mut reader = Reader::from_str(source.trim_start_matches('\u{feff}'));
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().allow_dangling_amp = true;
    let mut animation = Reanim::default();
    let mut track = None::<ReanimTrack>;
    let mut frame = None::<ReanimTransform>;
    let mut fps_seen = false;
    loop {
        match reader.read_event()? {
            Event::Start(element) => {
                let tag = element.name().0;
                match (&mut track, &mut frame, tag) {
                    (None, None, "fps") if !fps_seen => {
                        animation.fps = number(tag, &text(&mut reader)?)?;
                        fps_seen = true;
                    }
                    (None, None, "doScale" | "do_scale") => {
                        animation.do_scale = Some(
                            text(&mut reader)?
                                .trim()
                                .parse()
                                .map_err(|_| ReanimError::Xml("invalid doScale".into()))?,
                        );
                    }
                    (None, None, "track") => {
                        if animation.tracks.len() >= MAX_TRACKS {
                            return Err(ReanimError::LimitExceeded {
                                kind: "track",
                                value: animation.tracks.len() + 1,
                                max: MAX_TRACKS,
                            });
                        }
                        track = Some(ReanimTrack::default());
                    }
                    (Some(t), None, "name") => t.name = text(&mut reader)?,
                    (Some(t), None, "t") => {
                        if t.transforms.len() >= MAX_TRANSFORMS_PER_TRACK {
                            return Err(ReanimError::LimitExceeded {
                                kind: "transform",
                                value: t.transforms.len() + 1,
                                max: MAX_TRANSFORMS_PER_TRACK,
                            });
                        }
                        frame = Some(ReanimTransform::default());
                    }
                    (Some(_), Some(t), _) => set_field(t, tag, text(&mut reader)?)?,
                    _ => return Err(ReanimError::Xml(format!("unexpected <{tag}>"))),
                }
            }
            Event::End(element) => match element.name().0 {
                "t" if let (Some(t), Some(f)) = (&mut track, frame.take()) => t.transforms.push(f),
                "track" if let Some(t) = track.take() => animation.tracks.push(t),
                _ => return Err(ReanimError::Xml("unexpected closing tag".into())),
            },
            Event::Comment(_) | Event::Decl(_) => {}
            Event::Text(s) if s.as_ref().trim().is_empty() => {}
            Event::Eof if fps_seen && track.is_none() && frame.is_none() => return Ok(animation),
            Event::Eof => return Err(ReanimError::Xml("missing fps or unclosed element".into())),
            _ => return Err(ReanimError::Xml("unexpected content".into())),
        }
    }
}

/// Write a PopCap .reanim source with one element per frame, including blank frames.
pub fn encode_xml(animation: &Reanim) -> Result<String, ReanimError> {
    if !animation.fps.is_finite() {
        return Err(ReanimError::Xml("invalid fps".into()));
    }
    let mut out = format!("<fps>{}</fps>\n", animation.fps);
    if let Some(value) = animation.do_scale {
        writeln!(out, "<doScale>{value}</doScale>").unwrap();
    }
    for track in &animation.tracks {
        writeln!(out, "<track>\n<name>{}</name>", partial_escape(&track.name)).unwrap();
        for t in &track.transforms {
            out.push_str("<t>");
            for (tag, value) in [
                ("x", t.x),
                ("y", t.y),
                ("kx", t.kx),
                ("ky", t.ky),
                ("sx", t.sx),
                ("sy", t.sy),
                ("f", t.f),
                ("a", t.a),
            ] {
                if let Some(value) = value {
                    if !value.is_finite() {
                        return Err(ReanimError::Xml(format!("invalid number in <{tag}>")));
                    }
                    write!(out, "<{tag}>{value}</{tag}>").unwrap();
                }
            }
            for (tag, value) in [
                ("i", &t.i),
                ("resource", &t.resource),
                ("i2", &t.i2),
                ("resource2", &t.resource2),
                ("font", &t.font),
                ("text", &t.text),
            ] {
                if let Some(value) = value {
                    write!(out, "<{tag}>{}</{tag}>", partial_escape(value)).unwrap();
                }
            }
            out.push_str("</t>\n");
        }
        out.push_str("</track>\n");
    }
    Ok(out)
}
