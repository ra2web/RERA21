//! Palette (.pal), PCX image, and CSF string-table readers.

use std::collections::BTreeMap;

const MAX_INPUT: usize = 16 * 1024 * 1024;
const MAX_DIM: usize = 8192;
const MAX_PIXELS: usize = 4 * 1024 * 1024;
const PAL_BYTES: usize = 768;
const PCX_HEADER_LEN: usize = 128;
const PCX_PALETTE_MARKER: u8 = 0x0C;
const PCX_PALETTE_TAIL: usize = 1 + PAL_BYTES;
const MAX_CSF_LABELS: usize = 65_536;
const MAX_CSF_NAME_LEN: usize = 1024;
const MAX_CSF_VALUE_UNITS: usize = 1_048_576;
const TEAM_REMAP_START: u8 = 16;
/// Full-brightness multipliers for remappable indices 16..=31 (`level * 4`).
const TEAM_BRIGHTNESS: [u8; 16] = [
    252, 236, 220, 208, 192, 176, 164, 148, 132, 120, 104, 88, 76, 60, 44, 32,
];
/// Little-endian FourCC for trailing wide-string values (`STRW`).
const STRW_MAGIC: i32 = i32::from_le_bytes(*b"STRW");

/// Fixed 256-entry RGB palette. Stored channels are already scaled to 8-bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub colors: [[u8; 3]; 256],
}

impl Palette {
    /// Parses 256 packed 6-bit RGB triples (768 bytes), scaling each channel by 4.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() > MAX_INPUT {
            return Err("pal input too large".into());
        }
        if data.len() < PAL_BYTES {
            return Err("pal truncated".into());
        }
        let mut colors = [[0u8; 3]; 256];
        for (index, slot) in colors.iter_mut().enumerate() {
            let at = index * 3;
            slot[0] = data[at].saturating_mul(4);
            slot[1] = data[at + 1].saturating_mul(4);
            slot[2] = data[at + 2].saturating_mul(4);
        }
        Ok(Self { colors })
    }

    /// Builds RGBA for one entry. Index 0 is transparent; indices 16..=31 remap to
    /// `team` when provided. Transparency is decided by index only.
    pub fn rgba(&self, index: u8, team: Option<[u8; 3]>) -> [u8; 4] {
        let alpha = if index == 0 { 0 } else { 255 };
        let rgb = match team {
            Some(team) if (TEAM_REMAP_START..=31).contains(&index) => {
                let level = TEAM_BRIGHTNESS[usize::from(index - TEAM_REMAP_START)];
                [
                    scale_channel(team[0], level),
                    scale_channel(team[1], level),
                    scale_channel(team[2], level),
                ]
            }
            _ => self.colors[usize::from(index)],
        };
        [rgb[0], rgb[1], rgb[2], alpha]
    }
}

fn scale_channel(channel: u8, level: u8) -> u8 {
    ((u16::from(channel) * u16::from(level)) / 255) as u8
}

/// Decoded 8-bit PCX with trailing VGA palette, expanded to RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcx {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Pcx {
    /// Decodes a 256-color PCX (RLE or raw), applying magenta color-key transparency.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        if data.len() > MAX_INPUT {
            return Err("pcx input too large".into());
        }
        if data.len() < PCX_HEADER_LEN + PCX_PALETTE_TAIL {
            return Err("pcx truncated".into());
        }
        if data[0] != 0x0A {
            return Err("pcx invalid manufacturer".into());
        }
        let encoding = data[2];
        if encoding > 1 {
            return Err("pcx unsupported encoding".into());
        }
        let bits_per_pixel = data[3];
        let xmin = read_u16(data, 4)?;
        let ymin = read_u16(data, 6)?;
        let xmax = read_u16(data, 8)?;
        let ymax = read_u16(data, 10)?;
        if xmax < xmin || ymax < ymin {
            return Err("pcx invalid window".into());
        }
        let width = usize::from(xmax - xmin) + 1;
        let height = usize::from(ymax - ymin) + 1;
        if width > MAX_DIM || height > MAX_DIM {
            return Err("pcx dimension too large".into());
        }
        let nplanes = usize::from(data[65]);
        let bytes_per_line = usize::from(read_u16(data, 66)?);
        if bits_per_pixel != 8 || nplanes != 1 {
            return Err("pcx unsupported pixel format".into());
        }
        if bytes_per_line < width {
            return Err("pcx bytes-per-line too small".into());
        }
        let pixel_count = width
            .checked_mul(height)
            .ok_or_else(|| "pcx pixel count overflow".to_string())?;
        if pixel_count > MAX_PIXELS {
            return Err("pcx too many pixels".into());
        }
        let row_bytes = bytes_per_line
            .checked_mul(nplanes)
            .ok_or_else(|| "pcx row size overflow".to_string())?;
        let decoded_len = row_bytes
            .checked_mul(height)
            .ok_or_else(|| "pcx decode size overflow".to_string())?;

        let palette_at = data
            .len()
            .checked_sub(PCX_PALETTE_TAIL)
            .ok_or_else(|| "pcx truncated palette".to_string())?;
        if data[palette_at] != PCX_PALETTE_MARKER {
            return Err("pcx missing palette marker".into());
        }
        let palette = &data[palette_at + 1..palette_at + 1 + PAL_BYTES];
        let encoded = &data[PCX_HEADER_LEN..palette_at];
        let indices = if encoding == 1 {
            decode_pcx_rle(encoded, decoded_len)?
        } else {
            if encoded.len() < decoded_len {
                return Err("pcx truncated raw pixels".into());
            }
            encoded[..decoded_len].to_vec()
        };

        let mut rgba = Vec::with_capacity(
            pixel_count
                .checked_mul(4)
                .ok_or_else(|| "pcx rgba size overflow".to_string())?,
        );
        for y in 0..height {
            let row = y
                .checked_mul(row_bytes)
                .ok_or_else(|| "pcx row offset overflow".to_string())?;
            for x in 0..width {
                let index = usize::from(
                    *indices
                        .get(row + x)
                        .ok_or_else(|| "pcx index out of range".to_string())?,
                );
                let at = index * 3;
                let r = palette[at];
                let g = palette[at + 1];
                let b = palette[at + 2];
                let a = if r == 255 && g == 0 && b == 255 {
                    0
                } else {
                    255
                };
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }

        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

fn decode_pcx_rle(input: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut output = Vec::with_capacity(expected);
    let mut offset = 0usize;
    while output.len() < expected {
        let flag = *input
            .get(offset)
            .ok_or_else(|| "pcx truncated rle".to_string())?;
        offset += 1;
        if flag >= 0xC0 {
            let count = usize::from(flag & 0x3F);
            if count == 0 {
                return Err("pcx empty rle run".into());
            }
            let value = *input
                .get(offset)
                .ok_or_else(|| "pcx truncated rle value".to_string())?;
            offset += 1;
            if output.len().saturating_add(count) > expected {
                return Err("pcx rle exceeds image".into());
            }
            output.extend(std::iter::repeat_n(value, count));
        } else {
            output.push(flag);
        }
    }
    Ok(output)
}

/// Parses a CSF string table into label → value pairs. Labels keep their original case;
/// value bytes are bitwise-inverted UTF-16LE (including CJK).
pub fn parse_csf(data: &[u8]) -> Result<BTreeMap<String, String>, String> {
    if data.len() > MAX_INPUT {
        return Err("csf input too large".into());
    }
    if data.len() < 24 {
        return Err("csf truncated header".into());
    }
    let mut offset = 0usize;
    let _magic = read_i32(data, offset)?;
    offset += 4;
    let _version = read_i32(data, offset)?;
    offset += 4;
    let label_count = read_count(data, offset, MAX_CSF_LABELS, "csf label count")?;
    offset += 4;
    let _num_values = read_i32(data, offset)?;
    offset += 4;
    let _unused = read_i32(data, offset)?;
    offset += 4;
    let _language = read_i32(data, offset)?;
    offset += 4;

    let mut map = BTreeMap::new();
    for _ in 0..label_count {
        if offset
            .checked_add(8)
            .map(|end| end > data.len())
            .unwrap_or(true)
        {
            return Err("csf truncated label header".into());
        }
        let _label_magic = read_i32(data, offset)?;
        offset += 4;
        let value_count = read_i32(data, offset)?;
        offset += 4;
        let name_len = read_count(data, offset, MAX_CSF_NAME_LEN, "csf label name")?;
        offset += 4;
        let name_bytes = take_bytes(data, &mut offset, name_len, "csf label name")?;
        let label = bytes_to_latin1(name_bytes);

        if value_count & 1 != 0 {
            if offset
                .checked_add(8)
                .map(|end| end > data.len())
                .unwrap_or(true)
            {
                return Err("csf truncated value header".into());
            }
            let value_magic = read_i32(data, offset)?;
            offset += 4;
            let unit_count = read_count(data, offset, MAX_CSF_VALUE_UNITS, "csf value length")?;
            offset += 4;
            let byte_len = unit_count
                .checked_mul(2)
                .ok_or_else(|| "csf value length overflow".to_string())?;
            let value_bytes = take_bytes(data, &mut offset, byte_len, "csf value")?;
            let value = decode_inverted_utf16(value_bytes);
            if value_magic == STRW_MAGIC {
                let extra_len = read_count(data, offset, MAX_CSF_NAME_LEN, "csf extra")?;
                offset += 4;
                let _extra = take_bytes(data, &mut offset, extra_len, "csf extra")?;
            }
            map.insert(label, value);
        } else {
            map.insert(label, String::new());
        }
    }
    Ok(map)
}

fn decode_inverted_utf16(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let lo = !chunk[0];
        let hi = !chunk[1];
        units.push(u16::from_le_bytes([lo, hi]));
    }
    String::from_utf16_lossy(&units)
}

fn bytes_to_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn take_bytes<'a>(
    data: &'a [u8],
    offset: &mut usize,
    len: usize,
    label: &str,
) -> Result<&'a [u8], String> {
    let end = offset
        .checked_add(len)
        .ok_or_else(|| format!("{label} span overflow"))?;
    let slice = data
        .get(*offset..end)
        .ok_or_else(|| format!("{label} truncated"))?;
    *offset = end;
    Ok(slice)
}

fn read_count(data: &[u8], at: usize, max: usize, label: &str) -> Result<usize, String> {
    let value = read_i32(data, at)?;
    if value < 0 {
        return Err(format!("{label} negative"));
    }
    let value = value as usize;
    if value > max {
        return Err(format!("{label} too large"));
    }
    Ok(value)
}

fn read_u16(data: &[u8], at: usize) -> Result<u16, String> {
    let bytes = data
        .get(at..at + 2)
        .ok_or_else(|| "truncated u16".to_string())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_i32(data: &[u8], at: usize) -> Result<i32, String> {
    let bytes = data
        .get(at..at + 4)
        .ok_or_else(|| "truncated i32".to_string())?;
    Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pal_bytes() -> Vec<u8> {
        let mut bytes = vec![0u8; PAL_BYTES];
        // index 0 → RGB(0,0,0) after *4
        // index 1 → RGB(8,16,24) from 6-bit (2,4,6)
        bytes[3] = 2;
        bytes[4] = 4;
        bytes[5] = 6;
        // index 16 raw ignored when team remaps
        bytes[16 * 3] = 1;
        bytes[16 * 3 + 1] = 2;
        bytes[16 * 3 + 2] = 3;
        bytes
    }

    #[test]
    fn palette_scales_and_remaps_team_shades() {
        let pal = Palette::parse(&sample_pal_bytes()).expect("pal");
        assert_eq!(pal.colors[1], [8, 16, 24]);
        assert_eq!(pal.rgba(0, Some([255, 128, 64])), [0, 0, 0, 0]);
        assert_eq!(pal.rgba(1, None), [8, 16, 24, 255]);
        // index 16 brightness 252
        assert_eq!(pal.rgba(16, Some([255, 255, 255])), [252, 252, 252, 255]);
        // index 23 brightness 148
        assert_eq!(pal.rgba(23, Some([255, 1, 254])), [148, 0, 147, 255]);
        // neighbors of remap band keep stored RGB
        assert_eq!(
            pal.rgba(15, Some([255, 0, 0])),
            [pal.colors[15][0], pal.colors[15][1], pal.colors[15][2], 255]
        );
        assert_eq!(
            pal.rgba(32, Some([255, 0, 0])),
            [pal.colors[32][0], pal.colors[32][1], pal.colors[32][2], 255]
        );
    }

    #[test]
    fn palette_rejects_truncated() {
        assert!(Palette::parse(&[]).is_err());
        assert!(Palette::parse(&vec![0u8; PAL_BYTES - 1]).is_err());
    }

    fn build_pcx(width: u16, height: u16, indices: &[u8], palette_rgb: &[[u8; 3]; 256]) -> Vec<u8> {
        let bytes_per_line = ((width + 1) & !1) as usize; // even
        let mut header = vec![0u8; PCX_HEADER_LEN];
        header[0] = 0x0A;
        header[1] = 5;
        header[2] = 1; // RLE
        header[3] = 8;
        header[4..6].copy_from_slice(&0u16.to_le_bytes());
        header[6..8].copy_from_slice(&0u16.to_le_bytes());
        header[8..10].copy_from_slice(&(width - 1).to_le_bytes());
        header[10..12].copy_from_slice(&(height - 1).to_le_bytes());
        header[65] = 1;
        header[66..68].copy_from_slice(&(bytes_per_line as u16).to_le_bytes());
        header[68] = 1;

        let mut encoded = Vec::new();
        for y in 0..height as usize {
            let row = &indices[y * width as usize..(y + 1) * width as usize];
            for &pixel in row {
                if pixel < 0xC0 {
                    encoded.push(pixel);
                } else {
                    encoded.push(0xC1);
                    encoded.push(pixel);
                }
            }
            encoded.extend(vec![0u8; bytes_per_line.saturating_sub(width as usize)]);
        }

        let mut out = header;
        out.extend_from_slice(&encoded);
        out.push(PCX_PALETTE_MARKER);
        for color in palette_rgb {
            out.extend_from_slice(color);
        }
        out
    }

    #[test]
    fn pcx_decodes_rle_and_magenta_key() {
        let mut palette = [[0u8; 3]; 256];
        palette[0] = [255, 0, 255];
        palette[1] = [255, 0, 0];
        palette[2] = [0, 255, 0];
        let bytes = {
            let width = 2u16;
            let height = 2u16;
            let bytes_per_line = 2usize;
            let mut header = vec![0u8; PCX_HEADER_LEN];
            header[0] = 0x0A;
            header[1] = 5;
            header[2] = 1;
            header[3] = 8;
            header[8..10].copy_from_slice(&(width - 1).to_le_bytes());
            header[10..12].copy_from_slice(&(height - 1).to_le_bytes());
            header[65] = 1;
            header[66..68].copy_from_slice(&(bytes_per_line as u16).to_le_bytes());
            let mut body = Vec::new();
            // row0: literals 0,1
            body.extend_from_slice(&[0, 1]);
            // row1: RLE two greens
            body.extend_from_slice(&[0xC2, 2]);
            let mut out = header;
            out.extend_from_slice(&body);
            out.push(PCX_PALETTE_MARKER);
            for color in &palette {
                out.extend_from_slice(color);
            }
            out
        };

        let pcx = Pcx::parse(&bytes).expect("pcx");
        assert_eq!(pcx.width, 2);
        assert_eq!(pcx.height, 2);
        assert_eq!(
            pcx.rgba,
            vec![
                255, 0, 255, 0, // magenta keyed
                255, 0, 0, 255, // red
                0, 255, 0, 255, // green
                0, 255, 0, 255,
            ]
        );
    }

    #[test]
    fn pcx_rejects_truncated_and_bad_header() {
        assert!(Pcx::parse(&[]).is_err());
        let mut short = build_pcx(1, 1, &[0], &[[0; 3]; 256]);
        short.truncate(PCX_HEADER_LEN + 10);
        assert!(Pcx::parse(&short).is_err());
        let mut bad = build_pcx(1, 1, &[0], &[[0; 3]; 256]);
        bad[0] = 0;
        assert!(Pcx::parse(&bad).is_err());
    }

    fn put_i32(buf: &mut Vec<u8>, value: i32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    fn invert_utf16(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for unit in text.encode_utf16() {
            let bytes = unit.to_le_bytes();
            out.push(!bytes[0]);
            out.push(!bytes[1]);
        }
        out
    }

    fn build_csf(entries: &[(&str, Option<&str>)]) -> Vec<u8> {
        let mut buf = Vec::new();
        put_i32(&mut buf, i32::from_le_bytes(*b"CSF "));
        put_i32(&mut buf, 3);
        put_i32(&mut buf, entries.len() as i32);
        put_i32(
            &mut buf,
            entries.iter().filter(|(_, v)| v.is_some()).count() as i32,
        );
        put_i32(&mut buf, 0);
        put_i32(&mut buf, 0); // language
        for (label, value) in entries {
            put_i32(&mut buf, i32::from_le_bytes(*b"LABL"));
            put_i32(&mut buf, if value.is_some() { 1 } else { 0 });
            put_i32(&mut buf, label.len() as i32);
            buf.extend_from_slice(label.as_bytes());
            if let Some(text) = value {
                put_i32(&mut buf, i32::from_le_bytes(*b" RTS"));
                let inverted = invert_utf16(text);
                put_i32(&mut buf, (inverted.len() / 2) as i32);
                buf.extend_from_slice(&inverted);
            }
        }
        buf
    }

    #[test]
    fn csf_keeps_case_and_decodes_inverted_unicode() {
        let bytes = build_csf(&[
            ("Theme:Intro", Some("开场")),
            ("NAME:Mixed", Some("Hello")),
            ("EMPTY:Key", None),
        ]);
        let map = parse_csf(&bytes).expect("csf");
        assert_eq!(map.get("Theme:Intro").map(String::as_str), Some("开场"));
        assert_eq!(map.get("NAME:Mixed").map(String::as_str), Some("Hello"));
        assert_eq!(map.get("EMPTY:Key").map(String::as_str), Some(""));
        assert!(!map.contains_key("theme:intro"));
    }

    #[test]
    fn csf_skips_strw_extra_before_next_label() {
        let mut bytes = Vec::new();
        put_i32(&mut bytes, i32::from_le_bytes(*b"CSF "));
        put_i32(&mut bytes, 3);
        put_i32(&mut bytes, 2);
        put_i32(&mut bytes, 2);
        put_i32(&mut bytes, 0);
        put_i32(&mut bytes, 0); // language
        for (label, text, extra) in [("FIRST", "one", Some("extra")), ("SECOND", "two", None)] {
            put_i32(&mut bytes, i32::from_le_bytes(*b"LABL"));
            put_i32(&mut bytes, 1);
            put_i32(&mut bytes, label.len() as i32);
            bytes.extend_from_slice(label.as_bytes());
            let tag = if extra.is_some() { *b"STRW" } else { *b" RTS" };
            put_i32(&mut bytes, i32::from_le_bytes(tag));
            let inverted = invert_utf16(text);
            put_i32(&mut bytes, (inverted.len() / 2) as i32);
            bytes.extend_from_slice(&inverted);
            if let Some(extra) = extra {
                let extra_bytes = invert_utf16(extra);
                put_i32(&mut bytes, extra_bytes.len() as i32);
                bytes.extend_from_slice(&extra_bytes);
            }
        }
        let map = parse_csf(&bytes).expect("csf");
        assert_eq!(map.get("FIRST").map(String::as_str), Some("one"));
        assert_eq!(map.get("SECOND").map(String::as_str), Some("two"));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn csf_rejects_truncated_and_negative_counts() {
        assert!(parse_csf(&[]).is_err());
        let mut bytes = build_csf(&[("A", Some("B"))]);
        bytes.truncate(20);
        assert!(parse_csf(&bytes).is_err());
        let mut bad = Vec::new();
        put_i32(&mut bad, i32::from_le_bytes(*b"CSF "));
        put_i32(&mut bad, 3);
        put_i32(&mut bad, -1);
        put_i32(&mut bad, 0);
        put_i32(&mut bad, 0);
        put_i32(&mut bad, 0);
        assert!(parse_csf(&bad).is_err());
    }
}
