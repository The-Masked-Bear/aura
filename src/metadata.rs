//! Zero-dependency, lossless metadata extractor and binary bundle codec.
//!
//! Extracts structured tags (`META`), chapters (`CHAP`), synced lyrics (`LYRC`),
//! cover artwork (`ARTW`), and verbatim original metadata container blocks (`XMET`)
//! across WAV/RF64, FLAC, AIFF/AIFC, AU/SND, DSF, DSDIFF, MP3 (ID3v2/ID3v1/APEv2),
//! MP4/M4A/ALAC, Ogg (Opus/Vorbis/OggFLAC), WebM/Matroska, and WMA/ASF.

use crate::bits::{read_bytes, read_varint, write_varint};
use crate::container::{
    decode_artwork, decode_chapters, decode_lyrics, decode_raw_metadata, encode_artwork,
    encode_chapters, encode_lyrics, encode_raw_metadata, Artwork, Chapter, LyricLine, Metadata,
    RawMetaBlock, MAX_ARTWORK_BYTES, MAX_RAW_META_BLOCKS, MAX_RAW_META_TOTAL_BYTES,
};

const MAX_VORBIS_COMMENTS: usize = 65_536;
const MAX_OGG_HEADER_PACKET_BYTES: usize = MAX_RAW_META_TOTAL_BYTES;
const MAX_ID3_FRAMES: usize = 16_384;
const MAX_ASF_ITEMS: usize = 16_384;
const MAX_MKV_DEPTH: usize = 10;
const MAX_MP4_DEPTH: usize = 12;

/// Complete extracted metadata bundle for PCM, DSD, and WASM Web Audio conversions.
#[derive(Debug, Clone, Default)]
pub struct MetadataBundle {
    pub metadata: Metadata,
    pub chapters: Vec<Chapter>,
    pub lyrics: Vec<LyricLine>,
    pub artwork: Option<Artwork>,
    pub raw_metadata: Vec<RawMetaBlock>,
    /// True if one or more raw `XMET` blocks could not fit within container resource bounds.
    pub raw_truncated: bool,
    artwork_is_front: bool,
    raw_bytes_total: usize,
}

impl MetadataBundle {
    pub fn is_empty(&self) -> bool {
        self.metadata.tags.is_empty()
            && self.chapters.is_empty()
            && self.lyrics.is_empty()
            && self.artwork.is_none()
            && self.raw_metadata.is_empty()
    }

    pub fn raw_bytes_len(&self) -> usize {
        self.raw_metadata.iter().map(|b| b.bytes.len()).sum()
    }

    /// Add a tag value verbatim (stripping only NUL padding) and joining distinct multi-value entries with `" / "`.
    pub fn set_tag(&mut self, key: &str, value: &str) {
        let k = key.trim_end_matches('\0').trim();
        let v = value.trim_matches('\0');
        if k.is_empty() || v.is_empty() {
            return;
        }
        if let Some(existing) = self.metadata.tags.get(k) {
            if existing == v {
                return;
            }
            let merged = format!("{existing} / {v}");
            self.metadata.set(k, merged);
        } else {
            self.metadata.set(k, v);
        }
    }

    /// Set a fallback tag only when the key is not already present (used for ID3v1 after ID3v2).
    pub fn set_tag_if_empty(&mut self, key: &str, value: &str) {
        let k = key.trim_end_matches('\0').trim();
        let v = value.trim_matches('\0');
        if k.is_empty() || v.is_empty() {
            return;
        }
        if !self.metadata.tags.contains_key(k) {
            self.metadata.set(k, v);
        }
    }

    /// Store cover art while preferring explicit front-cover images (`type == 3`).
    pub fn set_artwork(&mut self, mut art: Artwork, is_front_cover: bool) {
        if art.bytes.is_empty() || art.bytes.len() > MAX_ARTWORK_BYTES {
            return;
        }
        art.mime = sniff_image_mime(&art.bytes, &art.mime);
        if self.artwork.is_none() || (is_front_cover && !self.artwork_is_front) {
            self.artwork = Some(art);
            self.artwork_is_front = is_front_cover;
        }
    }

    /// Append a verbatim original metadata block into `XMET` subject to resource bounds.
    pub fn push_raw(&mut self, kind: impl Into<String>, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if self.raw_metadata.len() >= MAX_RAW_META_BLOCKS {
            self.raw_truncated = true;
            return;
        }
        let Some(new_total) = self.raw_bytes_total.checked_add(bytes.len()) else {
            self.raw_truncated = true;
            return;
        };
        if new_total > MAX_RAW_META_TOTAL_BYTES {
            self.raw_truncated = true;
            return;
        }
        self.raw_bytes_total = new_total;
        self.raw_metadata.push(RawMetaBlock {
            kind: kind.into(),
            bytes: bytes.to_vec(),
        });
    }

    /// Binary encoding for transferring a `MetadataBundle` across the WASM boundary.
    pub fn encode(&self) -> Vec<u8> {
        let mut flags = 0u8;
        let meta = if !self.metadata.tags.is_empty() {
            flags |= 1;
            self.metadata.encode()
        } else {
            Vec::new()
        };
        let chaps = if !self.chapters.is_empty() {
            flags |= 2;
            encode_chapters(&self.chapters)
        } else {
            Vec::new()
        };
        let lyrc = if !self.lyrics.is_empty() {
            flags |= 4;
            encode_lyrics(&self.lyrics)
        } else {
            Vec::new()
        };
        let artw = if let Some(ref a) = self.artwork {
            flags |= 8;
            encode_artwork(a)
        } else {
            Vec::new()
        };
        let xmet = if !self.raw_metadata.is_empty() {
            flags |= 16;
            encode_raw_metadata(&self.raw_metadata)
        } else {
            Vec::new()
        };
        if self.raw_truncated {
            flags |= 32;
        }

        let mut out = Vec::with_capacity(
            2 + meta.len() + chaps.len() + lyrc.len() + artw.len() + xmet.len() + 26,
        );
        out.push(1); // bundle schema version 1
        out.push(flags);
        for part in [&meta, &chaps, &lyrc, &artw, &xmet] {
            if !part.is_empty() {
                write_varint(&mut out, part.len() as u64);
                out.extend_from_slice(part);
            }
        }
        if self.raw_truncated {
            out.push(1);
        }
        out
    }

    /// Decode a binary `MetadataBundle` encoded by [`MetadataBundle::encode`].
    pub fn decode(data: &[u8]) -> Result<Self, &'static str> {
        if data.len() < 2 {
            return Err("truncated MetadataBundle");
        }
        let mut pos = 0usize;
        let ver = read_bytes(data, &mut pos, 1)?[0];
        if ver != 1 {
            return Err("unsupported MetadataBundle version");
        }
        let flags = read_bytes(data, &mut pos, 1)?[0];
        let mut bundle = Self::default();
        if (flags & 1) != 0 {
            let len = read_varint(data, &mut pos)? as usize;
            let s = read_bytes(data, &mut pos, len)?;
            bundle.metadata = Metadata::decode(s)?;
        }
        if (flags & 2) != 0 {
            let len = read_varint(data, &mut pos)? as usize;
            let s = read_bytes(data, &mut pos, len)?;
            bundle.chapters = decode_chapters(s)?;
        }
        if (flags & 4) != 0 {
            let len = read_varint(data, &mut pos)? as usize;
            let s = read_bytes(data, &mut pos, len)?;
            bundle.lyrics = decode_lyrics(s)?;
        }
        if (flags & 8) != 0 {
            let len = read_varint(data, &mut pos)? as usize;
            let s = read_bytes(data, &mut pos, len)?;
            bundle.artwork = Some(decode_artwork(s)?);
        }
        if (flags & 16) != 0 {
            let len = read_varint(data, &mut pos)? as usize;
            let s = read_bytes(data, &mut pos, len)?;
            let blocks = decode_raw_metadata(s)?;
            let mut total = 0usize;
            for b in &blocks {
                total = total
                    .checked_add(b.bytes.len())
                    .ok_or("MetadataBundle XMET overflow")?;
            }
            bundle.raw_bytes_total = total;
            bundle.raw_metadata = blocks;
        }
        if (flags & 32) != 0 {
            bundle.raw_truncated = read_bytes(data, &mut pos, 1)?[0] != 0;
        }
        if pos != data.len() {
            return Err("trailing bytes in MetadataBundle");
        }
        Ok(bundle)
    }
}

/// Extract all available metadata, cover art, chapters, lyrics, and verbatim raw blocks.
pub fn extract_metadata_from_bytes(bytes: &[u8]) -> MetadataBundle {
    extract_metadata_with_sr(bytes, 0)
}

/// Extract metadata using an optional sample-rate hint (used when converting millisecond
/// `SYLT` lyrics or ID3v2 `CHAP` timestamps for formats whose header isn't parsed here).
pub fn extract_metadata_with_sr(bytes: &[u8], sample_rate_hint: u32) -> MetadataBundle {
    let mut out = MetadataBundle::default();
    if bytes.is_empty() {
        return out;
    }

    // Check WAV / RF64 first.
    if bytes.len() >= 12
        && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"RF64")
        && &bytes[8..12] == b"WAVE"
    {
        parse_wav_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check AIFF / AIFC.
    if bytes.len() >= 12
        && &bytes[0..4] == b"FORM"
        && (&bytes[8..12] == b"AIFF" || &bytes[8..12] == b"AIFC")
    {
        parse_aiff_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check AU / SND.
    if bytes.len() >= 24 && &bytes[0..4] == b".snd" {
        parse_au_metadata(bytes, &mut out);
        return out;
    }

    // Check Sony DSF.
    if bytes.len() >= 92 && &bytes[0..4] == b"DSD " && &bytes[28..32] == b"fmt " {
        parse_dsf_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check DSDIFF (.dff).
    if bytes.len() >= 16 && &bytes[0..4] == b"FRM8" && &bytes[12..16] == b"DSD " {
        parse_dff_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check leading ID3v2 prefix (common on MP3 and occasionally FLAC).
    let id3_end = parse_id3v2_prefix(bytes, &mut out, "ID3v2", sample_rate_hint);
    let body = bytes.get(id3_end..).unwrap_or(&[]);

    if body.len() >= 4 && &body[0..4] == b"fLaC" {
        parse_flac_metadata(body, &mut out, sample_rate_hint);
        parse_apev2_at_end(bytes, &mut out, "APEv2");
        parse_id3v1_at_end(bytes, &mut out, "ID3v1");
        return out;
    }

    // Check Ogg (Opus / Vorbis / OggFLAC).
    if bytes.len() >= 4 && &bytes[0..4] == b"OggS" {
        parse_ogg_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check MP4 / M4A / ALAC.
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        parse_mp4_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check WebM / Matroska.
    if bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        parse_mkv_metadata(bytes, &mut out, sample_rate_hint);
        return out;
    }

    // Check WMA / ASF.
    if bytes.len() >= 16 && bytes[0..16] == ASF_HEADER_GUID {
        parse_asf_metadata(bytes, &mut out);
        return out;
    }

    // MP3 / Unknown fallback: trailing APEv2 and ID3v1 (leading ID3v2 already parsed above).
    parse_apev2_at_end(bytes, &mut out, "APEv2");
    parse_id3v1_at_end(bytes, &mut out, "ID3v1");
    out
}

/// Detect image MIME type from magic bytes, falling back to `hint`.
pub fn sniff_image_mime(bytes: &[u8], hint: &str) -> String {
    if bytes.len() >= 3 && bytes[0..3] == [0xFF, 0xD8, 0xFF] {
        return "image/jpeg".into();
    }
    if bytes.len() >= 8 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return "image/png".into();
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return "image/gif".into();
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return "image/bmp".into();
    }
    if bytes.len() >= 4 && (&bytes[0..4] == b"II*\0" || &bytes[0..4] == b"MM\0*") {
        return "image/tiff".into();
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return "image/avif".into();
        }
        if brand == b"heic" || brand == b"heix" || brand == b"mif1" {
            return "image/heic".into();
        }
    }
    let clean = hint.trim().trim_end_matches('\0');
    if !clean.is_empty() && clean != "-->" {
        return match clean.to_ascii_lowercase().as_str() {
            "jpg" | "image/jpg" => "image/jpeg".into(),
            "png" => "image/png".into(),
            "gif" => "image/gif".into(),
            "webp" => "image/webp".into(),
            "bmp" => "image/bmp".into(),
            _ => clean.to_string(),
        };
    }
    if bytes.len() >= 5 && (bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml")) {
        return "image/svg+xml".into();
    }
    "application/octet-stream".into()
}

fn decode_latin1(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes[..end].iter().map(|&b| b as char).collect()
}

fn decode_latin1_keep_nul(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn decode_utf16(bytes: &[u8], default_be: bool) -> String {
    let (be, data) = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        (false, &bytes[2..])
    } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        (true, &bytes[2..])
    } else {
        (default_be, bytes)
    };
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| {
            if be {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect::<String>()
}

fn decode_id3_text_raw(encoding: u8, bytes: &[u8]) -> String {
    match encoding {
        0 => decode_latin1_keep_nul(bytes),
        1 => decode_utf16(bytes, false),
        2 => decode_utf16(bytes, true),
        3 => String::from_utf8_lossy(bytes).into_owned(),
        _ => decode_latin1_keep_nul(bytes),
    }
}

fn split_id3_nul(encoding: u8, bytes: &[u8]) -> (&[u8], &[u8]) {
    if encoding == 1 || encoding == 2 {
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            if bytes[i] == 0 && bytes[i + 1] == 0 {
                return (&bytes[..i], &bytes[i + 2..]);
            }
            i += 2;
        }
        (bytes, &[])
    } else if let Some(p) = bytes.iter().position(|&b| b == 0) {
        (&bytes[..p], &bytes[p + 1..])
    } else {
        (bytes, &[])
    }
}

fn read_synchsafe_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 || b[0] >= 0x80 || b[1] >= 0x80 || b[2] >= 0x80 || b[3] >= 0x80 {
        return None;
    }
    Some(((b[0] as u32) << 21) | ((b[1] as u32) << 14) | ((b[2] as u32) << 7) | (b[3] as u32))
}

fn remove_unsync(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        out.push(bytes[i]);
        if bytes[i] == 0xFF && i + 1 < bytes.len() && bytes[i + 1] == 0x00 {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_f80_be(b: &[u8]) -> f64 {
    if b.len() < 10 {
        return 0.0;
    }
    let sign = if (b[0] & 0x80) != 0 { -1.0 } else { 1.0 };
    let exp = (((b[0] & 0x7F) as i32) << 8) | (b[1] as i32);
    let mant = u64::from_be_bytes(b[2..10].try_into().unwrap());
    if (exp == 0 && mant == 0) || exp == 0x7FFF {
        return 0.0;
    }
    sign * (mant as f64) * 2.0f64.powi(exp - 16383 - 63)
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in input {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1u32 << bits) - 1;
        }
    }
    Some(out)
}

fn ms_to_frame(ms: u64, sample_rate: u32) -> u64 {
    let sr = if sample_rate > 0 { sample_rate } else { 44_100 } as u128;
    ((ms as u128 * sr) / 1000) as u64
}

fn ns_to_frame(ns: u64, sample_rate: u32) -> u64 {
    let sr = if sample_rate > 0 { sample_rate } else { 44_100 } as u128;
    ((ns as u128 * sr) / 1_000_000_000) as u64
}

// ============================================================================
// ID3v1 & ID3v2
// ============================================================================

const ID3V1_GENRES: &[&str] = &[
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast Fusion",
    "Bebob",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A capella",
    "Euro-House",
    "Dance Hall",
    "Goa",
    "Drum & Bass",
    "Club-House",
    "Hardcore",
    "Terror",
    "Indie",
    "BritPop",
    "Negerpunk",
    "Polsk Punk",
    "Beat",
    "Christian Gangsta Rap",
    "Heavy Metal",
    "Black Metal",
    "Crossover",
    "Contemporary Christian",
    "Christian Rock",
    "Merengue",
    "Salsa",
    "Thrash Metal",
    "Anime",
    "JPop",
    "Synthpop",
    "Abstract",
    "Art Rock",
    "Baroque",
    "Bhangra",
    "Big Beat",
    "Breakbeat",
    "Chillout",
    "Downtempo",
    "Dub",
    "EBM",
    "Eclectic",
    "Electro",
    "Electroclash",
    "Emo",
    "Experimental",
    "Garage",
    "Global",
    "IDM",
    "Illbient",
    "Industro-Goth",
    "Jam Band",
    "Krautrock",
    "Leftfield",
    "Lounge",
    "Math Rock",
    "New Romantic",
    "Nu-Breakz",
    "Post-Punk",
    "Post-Rock",
    "Psytrance",
    "Shoegaze",
    "Space Rock",
    "Trop Rock",
    "World Music",
    "Neoclassical",
    "Audiobook",
    "Audio Theatre",
    "Neue Deutsche Welle",
    "Podcast",
    "Indie Rock",
    "G-Funk",
    "Dubstep",
    "Garage Rock",
    "Psybient",
];

fn id3v1_genre(idx: u8) -> Option<&'static str> {
    ID3V1_GENRES.get(idx as usize).copied()
}

fn expand_id3_genre(raw: &str) -> String {
    let mut out = Vec::new();
    let mut rest = raw.trim();
    while rest.starts_with('(') {
        if rest.starts_with("((") {
            out.push(rest[1..].to_string());
            rest = "";
            break;
        }
        if let Some(close) = rest.find(')') {
            let code = &rest[1..close];
            let expanded = if code == "RX" {
                Some("Remix".to_string())
            } else if code == "CR" {
                Some("Cover".to_string())
            } else if let Ok(n) = code.parse::<u8>() {
                id3v1_genre(n).map(str::to_string)
            } else {
                None
            };
            if let Some(g) = expanded {
                out.push(g);
                rest = rest[close + 1..].trim();
                continue;
            }
        }
        break;
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    if out.is_empty() {
        raw.trim().to_string()
    } else {
        out.join(" / ")
    }
}

fn id3_frame_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "TIT2" | "TT2" => "title",
        "TPE1" | "TP1" => "artist",
        "TALB" | "TAL" => "album",
        "TPE2" | "TP2" => "albumartist",
        "TPE3" | "TP3" => "conductor",
        "TPE4" | "TP4" => "remixer",
        "TCOM" | "TCM" => "composer",
        "TEXT" | "TXT" => "lyricist",
        "TCON" | "TCO" => "genre",
        "TDRC" | "TYER" | "TYE" => "date",
        "TDRL" => "releasedate",
        "TDOR" | "TORY" => "originaldate",
        "TDEN" => "encodingtime",
        "TDTG" => "taggingtime",
        "TRCK" | "TRK" => "tracknumber",
        "TPOS" | "TPA" => "discnumber",
        "TCOP" | "TCR" => "copyright",
        "TPUB" | "TPB" => "publisher",
        "TENC" | "TEN" => "encodedby",
        "TSSE" | "TSS" => "encodersettings",
        "TBPM" | "TBP" => "bpm",
        "TKEY" | "TKE" => "initialkey",
        "TLAN" | "TLA" => "language",
        "TLEN" | "TLE" => "length",
        "TMOO" => "mood",
        "TIT1" | "TT1" => "grouping",
        "TIT3" | "TT3" => "subtitle",
        "TSOT" => "titlesort",
        "TSOP" => "artistsort",
        "TSOA" => "albumsort",
        "TSO2" => "albumartistsort",
        "TSOC" => "composersort",
        "TSRC" | "TRC" => "isrc",
        "TOAL" => "originalalbum",
        "TOPE" => "originalartist",
        "TMED" | "TMT" => "media",
        "TMCL" => "musiciancredits",
        "TIPL" => "involvedpeople",
        "TCMP" => "compilation",
        "TOWN" => "owner",
        "TRSN" => "radiostation",
        "TPRO" => "producednotice",
        _ => return None,
    })
}

/// Parse an ID3v2 header at the start of `bytes`, saving the entire verbatim tag in `raw_metadata`.
/// Returns the byte offset immediately after the ID3v2 tag (0 if no valid ID3v2 header exists).
pub fn parse_id3v2_prefix(
    bytes: &[u8],
    out: &mut MetadataBundle,
    raw_kind: &str,
    sample_rate_hint: u32,
) -> usize {
    parse_id3v2_prefix_opts(bytes, out, raw_kind, sample_rate_hint, true)
}

fn parse_id3v2_prefix_opts(
    bytes: &[u8],
    out: &mut MetadataBundle,
    raw_kind: &str,
    sample_rate_hint: u32,
    save_raw: bool,
) -> usize {
    if bytes.len() < 10 || &bytes[0..3] != b"ID3" {
        return 0;
    }
    let ver = bytes[3];
    if !(2..=4).contains(&ver) {
        return 0;
    }
    let flags = bytes[5];
    let Some(size) = read_synchsafe_u32(&bytes[6..10]).map(|v| v as usize) else {
        return 0;
    };
    let footer = if ver == 4 && (flags & 0x10) != 0 {
        10usize
    } else {
        0
    };
    let Some(body_end) = 10usize.checked_add(size) else {
        return 0;
    };
    let Some(total_end) = body_end.checked_add(footer) else {
        return 0;
    };
    if total_end > bytes.len() {
        return 0;
    }

    if save_raw {
        out.push_raw(raw_kind, &bytes[..total_end]);
    }

    let tag_unsync = (flags & 0x80) != 0;
    let body_cow: Vec<u8>;
    let body = if tag_unsync && ver <= 3 {
        body_cow = remove_unsync(&bytes[10..body_end]);
        &body_cow
    } else {
        &bytes[10..body_end]
    };

    let mut pos = 0usize;
    if (flags & 0x40) != 0 && ver >= 3 {
        if ver == 3 && body.len() >= 4 {
            let ext = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
            pos = 4usize.saturating_add(ext).min(body.len());
        } else if ver == 4 {
            if let Some(ext) = read_synchsafe_u32(body).map(|v| v as usize) {
                pos = ext.min(body.len());
            }
        }
    }

    for _ in 0..MAX_ID3_FRAMES {
        if ver == 2 {
            if pos + 6 > body.len() {
                break;
            }
            if body[pos] == 0 {
                break;
            }
            let id_bytes = &body[pos..pos + 3];
            let fsz = ((body[pos + 3] as usize) << 16)
                | ((body[pos + 4] as usize) << 8)
                | (body[pos + 5] as usize);
            pos += 6;
            if fsz == 0 || pos.checked_add(fsz).map_or(true, |e| e > body.len()) {
                break;
            }
            let id = String::from_utf8_lossy(id_bytes);
            parse_id3_frame(&id, &body[pos..pos + fsz], true, out, sample_rate_hint);
            pos += fsz;
        } else {
            if pos + 10 > body.len() {
                break;
            }
            if body[pos] == 0 {
                break;
            }
            let id_bytes = &body[pos..pos + 4];
            let fsz = if ver == 4 {
                match read_synchsafe_u32(&body[pos + 4..pos + 8]) {
                    Some(v) => v as usize,
                    None => break,
                }
            } else {
                u32::from_be_bytes(body[pos + 4..pos + 8].try_into().unwrap()) as usize
            };
            let fflags1 = body[pos + 9];
            pos += 10;
            if fsz == 0 || pos.checked_add(fsz).map_or(true, |e| e > body.len()) {
                break;
            }
            let raw_frame = &body[pos..pos + fsz];
            pos += fsz;
            // Skip compressed/encrypted frames (still preserved verbatim in raw ID3v2!).
            if ver == 3 && (fflags1 & 0xC0) != 0 {
                continue;
            }
            if ver == 4 && (fflags1 & 0x0C) != 0 {
                continue;
            }
            let mut fslice = raw_frame;
            if ver == 4 && (fflags1 & 0x01) != 0 {
                if fslice.len() < 4 {
                    continue;
                }
                fslice = &fslice[4..];
            }
            let unsync_buf: Vec<u8>;
            if ver == 4 && ((fflags1 & 0x02) != 0 || tag_unsync) {
                unsync_buf = remove_unsync(fslice);
                fslice = &unsync_buf;
            }
            let id = String::from_utf8_lossy(id_bytes);
            parse_id3_frame(&id, fslice, false, out, sample_rate_hint);
        }
    }

    total_end
}

fn parse_id3_frame(
    id: &str,
    data: &[u8],
    is_v22: bool,
    out: &mut MetadataBundle,
    sample_rate_hint: u32,
) {
    if data.is_empty() {
        return;
    }
    if id == "TXXX" || id == "TXX" {
        let enc = data[0];
        let (desc_raw, val_raw) = split_id3_nul(enc, &data[1..]);
        let desc = decode_id3_text_raw(enc, desc_raw)
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let val = decode_id3_text_raw(enc, val_raw);
        let key = if desc.is_empty() {
            "txxx".to_string()
        } else {
            desc
        };
        for part in val.split('\0') {
            if !part.is_empty() {
                out.set_tag(&key, part);
            }
        }
        return;
    }
    if id.starts_with('T') {
        let enc = data[0];
        let txt = decode_id3_text_raw(enc, &data[1..]);
        let mapped = id3_frame_key(id);
        let key_owned;
        let key = match mapped {
            Some(k) => k,
            None => {
                key_owned = format!("id3_{}", id.to_ascii_lowercase());
                key_owned.as_str()
            }
        };
        for part in txt.split('\0') {
            if part.is_empty() {
                continue;
            }
            if key == "genre" {
                out.set_tag(key, &expand_id3_genre(part));
            } else {
                out.set_tag(key, part);
            }
        }
        return;
    }
    if id == "COMM" || id == "COM" {
        if data.len() < 4 {
            return;
        }
        let enc = data[0];
        let lang = String::from_utf8_lossy(&data[1..4])
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let (desc_raw, val_raw) = split_id3_nul(enc, &data[4..]);
        let desc = decode_id3_text_raw(enc, desc_raw)
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let val = decode_id3_text_raw(enc, val_raw);
        let base = if desc.is_empty() || desc == "comment" {
            "comment".to_string()
        } else {
            format!("comment:{desc}")
        };
        let key = if out.metadata.tags.contains_key(&base) && !lang.is_empty() && lang != "xxx" {
            if desc.is_empty() || desc == "comment" {
                format!("comment:{lang}")
            } else {
                format!("comment:{lang}:{desc}")
            }
        } else {
            base
        };
        out.set_tag(&key, &val);
        return;
    }
    if id == "USLT" || id == "ULT" {
        if data.len() < 4 {
            return;
        }
        let enc = data[0];
        let lang = String::from_utf8_lossy(&data[1..4])
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let (desc_raw, val_raw) = split_id3_nul(enc, &data[4..]);
        let desc = decode_id3_text_raw(enc, desc_raw)
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let val = decode_id3_text_raw(enc, val_raw);
        let base = if desc.is_empty() {
            "lyrics".to_string()
        } else {
            format!("lyrics:{desc}")
        };
        let key = if out.metadata.tags.contains_key(&base) && !lang.is_empty() && lang != "xxx" {
            if desc.is_empty() {
                format!("lyrics:{lang}")
            } else {
                format!("lyrics:{lang}:{desc}")
            }
        } else {
            base
        };
        out.set_tag(&key, &val);
        return;
    }
    if id == "SYLT" || id == "SLT" {
        if data.len() < 6 {
            return;
        }
        let enc = data[0];
        let ts_fmt = data[4]; // 2 = ms, 1 = MPEG frames
        let (_, mut rest) = split_id3_nul(enc, &data[6..]);
        let mut parsed: Vec<(u64, String)> = Vec::new();
        while !rest.is_empty() {
            let (txt_raw, after_txt) = split_id3_nul(enc, rest);
            if after_txt.len() < 4 {
                break;
            }
            let ts = u32::from_be_bytes(after_txt[0..4].try_into().unwrap()) as u64;
            let text = decode_id3_text_raw(enc, txt_raw)
                .trim_matches('\0')
                .to_string();
            let frame = if ts_fmt == 2 {
                ms_to_frame(ts, sample_rate_hint)
            } else {
                ts
            };
            if !text.is_empty() {
                parsed.push((frame, text));
            }
            rest = &after_txt[4..];
        }
        if !parsed.is_empty() {
            let default_dur = ms_to_frame(3000, sample_rate_hint);
            for i in 0..parsed.len() {
                let start = parsed[i].0;
                let end = parsed
                    .get(i + 1)
                    .map(|n| n.0.max(start))
                    .unwrap_or(start + default_dur);
                out.lyrics.push(LyricLine {
                    start_frame: start,
                    end_frame: end,
                    text: parsed[i].1.clone(),
                });
            }
        }
        return;
    }
    if id == "WXXX" || id == "WXX" {
        let enc = data[0];
        let (desc_raw, url_raw) = split_id3_nul(enc, &data[1..]);
        let desc = decode_id3_text_raw(enc, desc_raw)
            .trim_matches('\0')
            .trim()
            .to_ascii_lowercase();
        let url = decode_latin1(url_raw);
        let key = if desc.is_empty() {
            "url".to_string()
        } else {
            format!("url:{desc}")
        };
        out.set_tag(&key, &url);
        return;
    }
    if id.starts_with('W') {
        let url = decode_latin1(data);
        out.set_tag(&format!("id3_{}", id.to_ascii_lowercase()), &url);
        return;
    }
    if id == "APIC" && !is_v22 {
        let enc = data[0];
        let (mime_raw, rest) = split_id3_nul(0, &data[1..]);
        if rest.is_empty() {
            return;
        }
        let pic_type = rest[0];
        let (_, img) = split_id3_nul(enc, &rest[1..]);
        let mime_hint = decode_latin1(mime_raw);
        if !img.is_empty() && mime_hint != "-->" {
            out.set_artwork(
                Artwork {
                    mime: mime_hint,
                    bytes: img.to_vec(),
                },
                pic_type == 3,
            );
        }
        return;
    }
    if id == "PIC" && is_v22 {
        if data.len() < 5 {
            return;
        }
        let enc = data[0];
        let fmt_hint = decode_latin1(&data[1..4]);
        let pic_type = data[4];
        let (_, img) = split_id3_nul(enc, &data[5..]);
        if !img.is_empty() && fmt_hint != "-->" {
            out.set_artwork(
                Artwork {
                    mime: fmt_hint,
                    bytes: img.to_vec(),
                },
                pic_type == 3,
            );
        }
        return;
    }
    if id == "CHAP" && !is_v22 {
        let (elem_raw, rest) = split_id3_nul(0, data);
        if rest.len() < 16 {
            return;
        }
        let start_ms = u32::from_be_bytes(rest[0..4].try_into().unwrap()) as u64;
        let mut title = decode_latin1(elem_raw);
        // Walk optional embedded sub-frames to extract TIT2 chapter title.
        let mut sp = 16usize;
        while sp + 10 <= rest.len() {
            let sid = &rest[sp..sp + 4];
            let ssz = u32::from_be_bytes(rest[sp + 4..sp + 8].try_into().unwrap()) as usize;
            sp += 10;
            if sp.checked_add(ssz).map_or(true, |e| e > rest.len()) {
                break;
            }
            if sid == b"TIT2" && ssz > 1 {
                let s = decode_id3_text_raw(rest[sp], &rest[sp + 1..sp + ssz])
                    .trim_matches('\0')
                    .to_string();
                if !s.is_empty() {
                    title = s;
                }
            }
            sp += ssz;
        }
        if !title.is_empty() {
            out.chapters.push(Chapter {
                start_frame: ms_to_frame(start_ms, sample_rate_hint),
                title,
            });
        }
        return;
    }
    if id == "UFID" {
        let (owner_raw, ident) = split_id3_nul(0, data);
        let owner = decode_latin1(owner_raw).to_ascii_lowercase();
        if !owner.is_empty() && !ident.is_empty() {
            if let Ok(s) = std::str::from_utf8(ident) {
                if !s.is_empty() && s.bytes().all(|b| (0x20..0x7F).contains(&b)) {
                    out.set_tag(&format!("ufid:{owner}"), s);
                }
            }
        }
        return;
    }
    if id == "POPM" {
        let (email_raw, rest) = split_id3_nul(0, data);
        if !rest.is_empty() {
            let rating = rest[0];
            let email = decode_latin1(email_raw);
            let key = if email.is_empty() {
                "rating".to_string()
            } else {
                format!("rating:{email}")
            };
            out.set_tag(&key, &rating.to_string());
        }
    }
}

fn parse_id3v1_at_end(bytes: &[u8], out: &mut MetadataBundle, raw_kind: &str) {
    if bytes.len() < 128 {
        return;
    }
    let tail = &bytes[bytes.len() - 128..];
    if &tail[0..3] != b"TAG" {
        return;
    }
    out.push_raw(raw_kind, tail);
    out.set_tag_if_empty("title", &decode_latin1(&tail[3..33]));
    out.set_tag_if_empty("artist", &decode_latin1(&tail[33..63]));
    out.set_tag_if_empty("album", &decode_latin1(&tail[63..93]));
    out.set_tag_if_empty("date", &decode_latin1(&tail[93..97]));
    if tail[125] == 0 && tail[126] != 0 {
        out.set_tag_if_empty("comment", &decode_latin1(&tail[97..125]));
        out.set_tag_if_empty("tracknumber", &tail[126].to_string());
    } else {
        out.set_tag_if_empty("comment", &decode_latin1(&tail[97..127]));
    }
    if let Some(g) = id3v1_genre(tail[127]) {
        out.set_tag_if_empty("genre", g);
    }
}

// ============================================================================
// APEv2
// ============================================================================

fn parse_apev2_at_end(bytes: &[u8], out: &mut MetadataBundle, raw_kind: &str) {
    let candidates = [
        bytes.len(),
        if bytes.len() >= 128 && &bytes[bytes.len() - 128..bytes.len() - 125] == b"TAG" {
            bytes.len() - 128
        } else {
            0
        },
    ];
    for end in candidates {
        if end < 32 {
            continue;
        }
        let footer = &bytes[end - 32..end];
        if &footer[0..8] != b"APETAGEX" {
            continue;
        }
        let ver = u32::from_le_bytes(footer[8..12].try_into().unwrap());
        let size = u32::from_le_bytes(footer[12..16].try_into().unwrap()) as usize; // items + footer
        let count = u32::from_le_bytes(footer[16..20].try_into().unwrap()) as usize;
        let flags = u32::from_le_bytes(footer[20..24].try_into().unwrap());
        if (ver != 2000 && ver != 1000) || size < 32 || size > end {
            continue;
        }
        let has_header = (flags & (1 << 31)) != 0;
        let start = if has_header {
            end.saturating_sub(size + 32)
        } else {
            end - size
        };
        let items_start = end - size;
        let items_end = end - 32;
        if items_start > items_end || start > items_start {
            continue;
        }
        out.push_raw(raw_kind, &bytes[start..end]);

        let mut pos = items_start;
        for _ in 0..count.min(MAX_ID3_FRAMES) {
            if pos + 8 > items_end {
                break;
            }
            let vlen = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            let iflags = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            pos += 8;
            let Some(nul_rel) = bytes[pos..items_end].iter().position(|&b| b == 0) else {
                break;
            };
            let key = String::from_utf8_lossy(&bytes[pos..pos + nul_rel]).to_ascii_lowercase();
            pos += nul_rel + 1;
            if pos.checked_add(vlen).map_or(true, |e| e > items_end) {
                break;
            }
            let val = &bytes[pos..pos + vlen];
            pos += vlen;

            let item_kind = (iflags >> 1) & 0x03;
            if item_kind == 0 {
                // UTF-8 text (multi-value items are NUL-separated).
                let s = String::from_utf8_lossy(val);
                let norm_key = match key.as_str() {
                    "year" => "date",
                    "track" => "tracknumber",
                    "disc" => "discnumber",
                    "album artist" => "albumartist",
                    other => other,
                };
                for part in s.split('\0') {
                    out.set_tag(norm_key, part);
                }
            } else if item_kind == 1 && key.starts_with("cover art") {
                if let Some(nul) = val.iter().position(|&b| b == 0) {
                    let img = &val[nul + 1..];
                    let is_front = key.contains("front");
                    out.set_artwork(
                        Artwork {
                            mime: String::new(),
                            bytes: img.to_vec(),
                        },
                        is_front,
                    );
                }
            }
        }
        return;
    }
}

// ============================================================================
// FLAC / VorbisComment / Picture / Cuesheet
// ============================================================================

/// Parse a FLAC `PICTURE` metadata block payload, returning `(picture_type, Artwork)`.
pub(crate) fn parse_flac_picture(blk: &[u8]) -> Option<(u32, Artwork)> {
    if blk.len() < 32 {
        return None;
    }
    let pic_type = u32::from_be_bytes(blk.get(0..4)?.try_into().ok()?);
    let mut pos = 4usize;
    let mlen = u32::from_be_bytes(blk.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos = pos.checked_add(4)?;
    let mime = std::str::from_utf8(blk.get(pos..pos + mlen)?)
        .ok()?
        .to_string();
    pos = pos.checked_add(mlen)?;
    let dlen = u32::from_be_bytes(blk.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos = pos.checked_add(4)?.checked_add(dlen)?.checked_add(16)?;
    let ilen = u32::from_be_bytes(blk.get(pos..pos + 4)?.try_into().ok()?) as usize;
    pos = pos.checked_add(4)?;
    if ilen == 0 || ilen > MAX_ARTWORK_BYTES {
        return None;
    }
    let bytes = blk.get(pos..pos + ilen)?.to_vec();
    let mime = sniff_image_mime(&bytes, &mime);
    Some((pic_type, Artwork { mime, bytes }))
}

/// Parse a Vorbis comment block (used by FLAC, OpusTags, and Ogg Vorbis) preserving ALL keys.
pub(crate) fn parse_vorbis_comment_all(blk: &[u8], out: &mut MetadataBundle, sample_rate: u32) {
    if blk.len() < 8 {
        return;
    }
    let vlen = u32::from_le_bytes(blk[0..4].try_into().unwrap()) as usize;
    let mut pos = match 4usize.checked_add(vlen) {
        Some(p) if p + 4 <= blk.len() => p,
        _ => return,
    };
    if vlen > 0 {
        if let Ok(vendor) = std::str::from_utf8(&blk[4..4 + vlen]) {
            if !vendor.is_empty() {
                out.set_tag_if_empty("vorbis_vendor", vendor);
            }
        }
    }
    let count = u32::from_le_bytes(blk[pos..pos + 4].try_into().unwrap()) as usize;
    pos += 4;
    let mut chap_times: Vec<(String, u64)> = Vec::new();
    let mut chap_names: Vec<(String, String)> = Vec::new();

    for _ in 0..count.min(MAX_VORBIS_COMMENTS) {
        if pos + 4 > blk.len() {
            break;
        }
        let len = u32::from_le_bytes(blk[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if pos.checked_add(len).map_or(true, |e| e > blk.len()) {
            break;
        }
        if let Ok(s) = std::str::from_utf8(&blk[pos..pos + len]) {
            if let Some((k, v)) = s.split_once('=') {
                let kl = k.to_ascii_lowercase();
                if kl == "metadata_block_picture" {
                    if let Some(raw_pic) = decode_base64(v.as_bytes()) {
                        if let Some((ptype, art)) = parse_flac_picture(&raw_pic) {
                            out.set_artwork(art, ptype == 3);
                        }
                    }
                } else {
                    if kl.starts_with("chapter")
                        && kl.len() == 10
                        && kl[7..].bytes().all(|b| b.is_ascii_digit())
                    {
                        if let Some(ms) = parse_hms_ms(v) {
                            chap_times.push((kl[7..].to_string(), ms));
                        }
                    } else if kl.starts_with("chapter") && kl.ends_with("name") && kl.len() == 14 {
                        let id = &kl[7..10];
                        if id.bytes().all(|b| b.is_ascii_digit()) {
                            chap_names.push((id.to_string(), v.to_string()));
                        }
                    }
                    out.set_tag(&kl, v);
                }
            }
        }
        pos += len;
    }

    if !chap_times.is_empty() && out.chapters.is_empty() {
        for (id, ms) in chap_times {
            let title = chap_names
                .iter()
                .find(|(nid, _)| nid == &id)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| format!("Chapter {id}"));
            out.chapters.push(Chapter {
                start_frame: ms_to_frame(ms, sample_rate),
                title,
            });
        }
    }
}

fn parse_hms_ms(s: &str) -> Option<u64> {
    let mut parts = s.trim().split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let sec_str = parts.next()?;
    let (sec_s, frac_s) = sec_str.split_once('.').unwrap_or((sec_str, "0"));
    let sec: u64 = sec_s.parse().ok()?;
    let mut ms = 0u64;
    let frac_bytes = frac_s.as_bytes();
    for i in 0..3 {
        let d = frac_bytes
            .get(i)
            .copied()
            .filter(|b| b.is_ascii_digit())
            .map(|b| (b - b'0') as u64)
            .unwrap_or(0);
        ms = ms * 10 + d;
    }
    Some(((h * 3600 + m * 60 + sec) * 1000) + ms)
}

fn parse_flac_cuesheet(blk: &[u8], out: &mut MetadataBundle) {
    // Format: media_catalog[128], lead_in[8], is_cd[1], reserved[258], num_tracks[1]
    if blk.len() < 396 {
        return;
    }
    let num_tracks = blk[395] as usize;
    let mut pos = 396usize;
    let mut chapters = Vec::new();
    for _ in 0..num_tracks {
        if pos + 36 > blk.len() {
            break;
        }
        let track_offset = u64::from_be_bytes(blk[pos..pos + 8].try_into().unwrap());
        let track_num = blk[pos + 8];
        let num_indices = blk[pos + 35] as usize;
        pos += 36;
        let mut idx01 = None;
        for _ in 0..num_indices {
            if pos + 12 > blk.len() {
                return;
            }
            let ioff = u64::from_be_bytes(blk[pos..pos + 8].try_into().unwrap());
            let inum = blk[pos + 8];
            if inum == 1 {
                idx01 = Some(track_offset.saturating_add(ioff));
            }
            pos += 12;
        }
        if track_num != 170 && track_num != 255 {
            chapters.push(Chapter {
                start_frame: idx01.unwrap_or(track_offset),
                title: format!("Track {track_num:02}"),
            });
        }
    }
    if !chapters.is_empty() && out.chapters.is_empty() {
        out.chapters = chapters;
    }
}

fn parse_flac_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    if bytes.len() < 4 || &bytes[0..4] != b"fLaC" {
        return;
    }
    let mut pos = 4usize;
    let mut sr = sr_hint;
    loop {
        if pos + 4 > bytes.len() {
            break;
        }
        let is_last = (bytes[pos] & 0x80) != 0;
        let btype = bytes[pos] & 0x7F;
        let blen = ((bytes[pos + 1] as usize) << 16)
            | ((bytes[pos + 2] as usize) << 8)
            | (bytes[pos + 3] as usize);
        pos += 4;
        let Some(end) = pos.checked_add(blen) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let blk = &bytes[pos..end];
        pos = end;
        match btype {
            0 => {
                if blk.len() >= 18 {
                    let parsed_sr = ((blk[10] as u32) << 12)
                        | ((blk[11] as u32) << 4)
                        | ((blk[12] as u32) >> 4);
                    if parsed_sr > 0 {
                        sr = parsed_sr;
                    }
                }
            }
            1 | 3 => { /* PADDING / SEEKTABLE skipped */ }
            2 => out.push_raw("FLAC:APPLICATION", blk),
            4 => {
                out.push_raw("FLAC:VORBIS_COMMENT", blk);
                parse_vorbis_comment_all(blk, out, sr);
            }
            5 => {
                out.push_raw("FLAC:CUESHEET", blk);
                parse_flac_cuesheet(blk, out);
            }
            6 => {
                out.push_raw("FLAC:PICTURE", blk);
                if let Some((ptype, art)) = parse_flac_picture(blk) {
                    out.set_artwork(art, ptype == 3);
                }
            }
            other => {
                out.push_raw(format!("FLAC:BLOCK_{other}"), blk);
            }
        }
        if is_last {
            break;
        }
    }
}

// ============================================================================
// WAV / RF64
// ============================================================================

fn wav_info_key(id: &str) -> String {
    match id {
        "INAM" => "title".into(),
        "IART" => "artist".into(),
        "IPRD" => "album".into(),
        "ICRD" => "date".into(),
        "IGNR" => "genre".into(),
        "ICMT" => "comment".into(),
        "ITRK" | "TRCK" => "tracknumber".into(),
        "ICOP" => "copyright".into(),
        "ISFT" => "encoder".into(),
        "IENG" => "engineer".into(),
        "ITCH" => "technician".into(),
        "ISBJ" => "subject".into(),
        "IKEY" => "keywords".into(),
        "IMED" => "media".into(),
        "ISRC" => "source".into(),
        "ISRF" => "sourceform".into(),
        "IPUB" => "publisher".into(),
        "ILNG" => "language".into(),
        "IARL" => "archivallocation".into(),
        "ICMS" => "commissioned".into(),
        "ISMP" => "smptetimecode".into(),
        "IDIT" => "digitizationtime".into(),
        "ICRP" => "cropped".into(),
        "IDIM" => "dimensions".into(),
        "IDPI" => "dotsperinch".into(),
        "IPLT" => "palette".into(),
        "ISHP" => "sharpness".into(),
        other => format!("wav_info_{}", other.trim().to_ascii_lowercase()),
    }
}

fn parse_wav_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    let is_rf64 = &bytes[0..4] == b"RF64";
    let mut pos = 12usize;
    let mut sr = sr_hint;
    let mut rf64_table: std::collections::BTreeMap<[u8; 4], u64> =
        std::collections::BTreeMap::new();
    let mut rf64_data_size = 0u64;
    let mut cue_points: Vec<(u32, u64)> = Vec::new();
    let mut adtl_labels: Vec<(u32, String)> = Vec::new();

    while pos + 8 <= bytes.len() {
        let id: [u8; 4] = bytes[pos..pos + 4].try_into().unwrap();
        let raw_sz = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as u64;
        pos += 8;
        let sz_u64 = if is_rf64 && raw_sz == 0xFFFF_FFFF {
            if &id == b"data" {
                rf64_data_size
            } else {
                rf64_table.get(&id).copied().unwrap_or(raw_sz)
            }
        } else {
            raw_sz
        };
        let Ok(sz) = usize::try_from(sz_u64) else {
            break;
        };
        let Some(end) = pos.checked_add(sz) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let chunk = &bytes[pos..end];
        let id_str = String::from_utf8_lossy(&id);

        match &id {
            b"ds64" => {
                if chunk.len() >= 28 {
                    rf64_data_size = u64::from_le_bytes(chunk[8..16].try_into().unwrap());
                    let table_len = u32::from_le_bytes(chunk[24..28].try_into().unwrap()) as usize;
                    let mut tp = 28usize;
                    for _ in 0..table_len.min(64) {
                        if tp + 12 > chunk.len() {
                            break;
                        }
                        let tid: [u8; 4] = chunk[tp..tp + 4].try_into().unwrap();
                        let tsz = u64::from_le_bytes(chunk[tp + 4..tp + 12].try_into().unwrap());
                        rf64_table.insert(tid, tsz);
                        tp += 12;
                    }
                }
            }
            b"fmt " => {
                if chunk.len() >= 8 {
                    let parsed_sr = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
                    if parsed_sr > 0 {
                        sr = parsed_sr;
                    }
                }
            }
            b"data" | b"fact" | b"JUNK" | b"junk" | b"PAD " | b"FLLR" => {}
            b"LIST" | b"list" => {
                if chunk.len() >= 4 {
                    let ltype = &chunk[0..4];
                    let ltype_s = String::from_utf8_lossy(ltype);
                    out.push_raw(format!("WAV:LIST:{ltype_s}"), chunk);
                    let mut sp = 4usize;
                    while sp + 8 <= chunk.len() {
                        let sid = &chunk[sp..sp + 4];
                        let ssz =
                            u32::from_le_bytes(chunk[sp + 4..sp + 8].try_into().unwrap()) as usize;
                        sp += 8;
                        let Some(send) = sp.checked_add(ssz) else {
                            break;
                        };
                        if send > chunk.len() {
                            break;
                        }
                        let sdata = &chunk[sp..send];
                        if ltype == b"INFO" {
                            let sid_s = String::from_utf8_lossy(sid);
                            let val = String::from_utf8_lossy(sdata);
                            out.set_tag(&wav_info_key(&sid_s), val.trim_end_matches('\0'));
                        } else if ltype == b"adtl"
                            && (sid == b"labl" || sid == b"note")
                            && sdata.len() >= 4
                        {
                            let cid = u32::from_le_bytes(sdata[0..4].try_into().unwrap());
                            let txt = String::from_utf8_lossy(&sdata[4..])
                                .trim_end_matches('\0')
                                .to_string();
                            if !txt.is_empty() {
                                if sid == b"labl" {
                                    adtl_labels.push((cid, txt));
                                } else {
                                    out.set_tag(&format!("wav_cue_note_{cid}"), &txt);
                                }
                            }
                        }
                        sp = send.saturating_add(ssz & 1);
                    }
                }
            }
            b"bext" => {
                out.push_raw("WAV:bext", chunk);
                if chunk.len() >= 348 {
                    out.set_tag("bwf_description", &decode_latin1(&chunk[0..256]));
                    out.set_tag("bwf_originator", &decode_latin1(&chunk[256..288]));
                    out.set_tag("bwf_originator_ref", &decode_latin1(&chunk[288..320]));
                    out.set_tag("bwf_origination_date", &decode_latin1(&chunk[320..330]));
                    out.set_tag("bwf_origination_time", &decode_latin1(&chunk[330..338]));
                    let tref = u64::from_le_bytes(chunk[338..346].try_into().unwrap());
                    if tref > 0 {
                        out.set_tag("bwf_time_reference", &tref.to_string());
                    }
                    if chunk.len() > 602 {
                        let hist = String::from_utf8_lossy(&chunk[602..]);
                        out.set_tag("bwf_coding_history", hist.trim_end_matches('\0'));
                    }
                }
            }
            b"id3 " | b"ID3 " => {
                let parsed = parse_id3v2_prefix_opts(chunk, out, "WAV:ID3v2", sr, false);
                if parsed > 0 {
                    out.push_raw("WAV:ID3v2", chunk);
                } else {
                    out.push_raw(format!("WAV:{id_str}"), chunk);
                }
            }
            b"cue " => {
                out.push_raw("WAV:cue ", chunk);
                if chunk.len() >= 4 {
                    let count = u32::from_le_bytes(chunk[0..4].try_into().unwrap()) as usize;
                    let mut cp = 4usize;
                    for _ in 0..count.min(4096) {
                        if cp + 24 > chunk.len() {
                            break;
                        }
                        let cid = u32::from_le_bytes(chunk[cp..cp + 4].try_into().unwrap());
                        let sample_off =
                            u32::from_le_bytes(chunk[cp + 20..cp + 24].try_into().unwrap()) as u64;
                        cue_points.push((cid, sample_off));
                        cp += 24;
                    }
                }
            }
            _ => {
                out.push_raw(format!("WAV:{id_str}"), chunk);
            }
        }

        pos = end.saturating_add(sz & 1);
    }

    if !cue_points.is_empty() && out.chapters.is_empty() {
        for (cid, frame) in cue_points {
            let title = adtl_labels
                .iter()
                .find(|(lid, _)| *lid == cid)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| format!("Marker {cid}"));
            out.chapters.push(Chapter {
                start_frame: frame,
                title,
            });
        }
    }
}

// ============================================================================
// AIFF / AIFC
// ============================================================================

fn parse_aiff_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    let mut pos = 12usize;
    let mut sr = sr_hint;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let Some(end) = pos.checked_add(sz) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let chunk = &bytes[pos..end];
        let id_s = String::from_utf8_lossy(id);
        match id {
            b"COMM" => {
                if chunk.len() >= 18 {
                    let parsed_sr = parse_f80_be(&chunk[8..18]).round() as u32;
                    if parsed_sr > 0 {
                        sr = parsed_sr;
                    }
                }
            }
            b"SSND" | b"FVER" | b"JUNK" | b"PAD " => {}
            b"NAME" => {
                out.push_raw("AIFF:NAME", chunk);
                out.set_tag("title", &String::from_utf8_lossy(chunk));
            }
            b"AUTH" => {
                out.push_raw("AIFF:AUTH", chunk);
                out.set_tag("artist", &String::from_utf8_lossy(chunk));
            }
            b"(c) " => {
                out.push_raw("AIFF:(c) ", chunk);
                out.set_tag("copyright", &String::from_utf8_lossy(chunk));
            }
            b"ANNO" => {
                out.push_raw("AIFF:ANNO", chunk);
                out.set_tag("comment", &String::from_utf8_lossy(chunk));
            }
            b"COMT" => {
                out.push_raw("AIFF:COMT", chunk);
                if chunk.len() >= 2 {
                    let n = u16::from_be_bytes([chunk[0], chunk[1]]) as usize;
                    let mut cp = 2usize;
                    for _ in 0..n.min(1024) {
                        if cp + 8 > chunk.len() {
                            break;
                        }
                        let clen = u16::from_be_bytes([chunk[cp + 6], chunk[cp + 7]]) as usize;
                        cp += 8;
                        if cp.checked_add(clen).map_or(true, |e| e > chunk.len()) {
                            break;
                        }
                        out.set_tag("comment", &String::from_utf8_lossy(&chunk[cp..cp + clen]));
                        cp += clen + (clen & 1);
                    }
                }
            }
            b"MARK" => {
                out.push_raw("AIFF:MARK", chunk);
                if chunk.len() >= 2 && out.chapters.is_empty() {
                    let n = u16::from_be_bytes([chunk[0], chunk[1]]) as usize;
                    let mut mp = 2usize;
                    for _ in 0..n.min(4096) {
                        if mp + 7 > chunk.len() {
                            break;
                        }
                        let mid = u16::from_be_bytes([chunk[mp], chunk[mp + 1]]);
                        let frame =
                            u32::from_be_bytes(chunk[mp + 2..mp + 6].try_into().unwrap()) as u64;
                        let nlen = chunk[mp + 6] as usize;
                        mp += 7;
                        if mp.checked_add(nlen).map_or(true, |e| e > chunk.len()) {
                            break;
                        }
                        let name = String::from_utf8_lossy(&chunk[mp..mp + nlen]).into_owned();
                        out.chapters.push(Chapter {
                            start_frame: frame,
                            title: if name.is_empty() {
                                format!("Marker {mid}")
                            } else {
                                name
                            },
                        });
                        mp += nlen + (usize::from(nlen & 1 == 0)); // Pascal string byte count + len byte padded to even
                    }
                }
            }
            b"ID3 " | b"id3 " => {
                let parsed = parse_id3v2_prefix_opts(chunk, out, "AIFF:ID3v2", sr, false);
                if parsed > 0 {
                    out.push_raw("AIFF:ID3v2", chunk);
                } else {
                    out.push_raw(format!("AIFF:{id_s}"), chunk);
                }
            }
            _ => {
                out.push_raw(format!("AIFF:{id_s}"), chunk);
            }
        }
        pos = end.saturating_add(sz & 1);
    }
}

// ============================================================================
// AU / SND, DSF, DSDIFF (.dff)
// ============================================================================

fn parse_au_metadata(bytes: &[u8], out: &mut MetadataBundle) {
    let data_offset = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if data_offset > 24 && data_offset <= bytes.len() {
        let ann = &bytes[24..data_offset];
        let trimmed_end = ann
            .iter()
            .rposition(|&b| b != 0)
            .map(|i| i + 1)
            .unwrap_or(0);
        if trimmed_end > 0 {
            out.push_raw("AU:annotation", ann);
            if let Ok(s) = std::str::from_utf8(&ann[..trimmed_end]) {
                out.set_tag("comment", s);
            }
        }
    }
}

fn parse_dsf_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    let sr = u32::from_le_bytes(bytes[56..60].try_into().unwrap());
    let eff_sr = if sr > 0 { sr } else { sr_hint };
    let meta_off_u64 = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
    if let Ok(off) = usize::try_from(meta_off_u64) {
        if off >= 92 && off < bytes.len() {
            let tail = &bytes[off..];
            let parsed = parse_id3v2_prefix_opts(tail, out, "DSF:ID3v2", eff_sr, false);
            if parsed > 0 {
                out.push_raw("DSF:ID3v2", tail);
            } else {
                out.push_raw("DSF:METADATA", tail);
            }
        }
    }
}

fn parse_dff_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    let mut pos = 16usize;
    let mut sr = sr_hint;
    while pos + 12 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz_u64 = u64::from_be_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        pos += 12;
        let Ok(sz) = usize::try_from(sz_u64) else {
            break;
        };
        let Some(end) = pos.checked_add(sz) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        let chunk = &bytes[pos..end];
        let id_s = String::from_utf8_lossy(id);
        match id {
            b"PROP" if chunk.len() >= 4 && &chunk[0..4] == b"SND " => {
                let mut sp = 4usize;
                while sp + 12 <= chunk.len() {
                    let sid = &chunk[sp..sp + 4];
                    let ssz_u64 = u64::from_be_bytes(chunk[sp + 4..sp + 12].try_into().unwrap());
                    sp += 12;
                    let Ok(ssz) = usize::try_from(ssz_u64) else {
                        break;
                    };
                    let Some(send) = sp.checked_add(ssz) else {
                        break;
                    };
                    if send > chunk.len() {
                        break;
                    }
                    if sid == b"FS  " && ssz >= 4 {
                        let parsed_sr = u32::from_be_bytes(chunk[sp..sp + 4].try_into().unwrap());
                        if parsed_sr > 0 {
                            sr = parsed_sr;
                        }
                    }
                    sp = send.saturating_add(ssz & 1);
                }
            }
            b"DSD " | b"DST " | b"FVER" | b"JUNK" | b"PAD " => {}
            b"COMT" => {
                out.push_raw("DFF:COMT", chunk);
                if chunk.len() >= 2 {
                    let n = u16::from_be_bytes([chunk[0], chunk[1]]) as usize;
                    let mut cp = 2usize;
                    for _ in 0..n.min(1024) {
                        if cp + 14 > chunk.len() {
                            break;
                        }
                        let clen = u32::from_be_bytes(chunk[cp + 10..cp + 14].try_into().unwrap())
                            as usize;
                        cp += 14;
                        if cp.checked_add(clen).map_or(true, |e| e > chunk.len()) {
                            break;
                        }
                        out.set_tag("comment", &String::from_utf8_lossy(&chunk[cp..cp + clen]));
                        cp += clen + (clen & 1);
                    }
                }
            }
            b"DIIN" => {
                out.push_raw("DFF:DIIN", chunk);
                let mut sp = 0usize;
                while sp + 12 <= chunk.len() {
                    let sid = &chunk[sp..sp + 4];
                    let ssz_u64 = u64::from_be_bytes(chunk[sp + 4..sp + 12].try_into().unwrap());
                    sp += 12;
                    let Ok(ssz) = usize::try_from(ssz_u64) else {
                        break;
                    };
                    let Some(send) = sp.checked_add(ssz) else {
                        break;
                    };
                    if send > chunk.len() {
                        break;
                    }
                    let sub = &chunk[sp..send];
                    if sid == b"DITI" && sub.len() >= 4 {
                        let tlen = u32::from_be_bytes(sub[0..4].try_into().unwrap()) as usize;
                        if 4 + tlen <= sub.len() {
                            out.set_tag("title", &String::from_utf8_lossy(&sub[4..4 + tlen]));
                        }
                    } else if sid == b"DIAR" && sub.len() >= 4 {
                        let tlen = u32::from_be_bytes(sub[0..4].try_into().unwrap()) as usize;
                        if 4 + tlen <= sub.len() {
                            out.set_tag("artist", &String::from_utf8_lossy(&sub[4..4 + tlen]));
                        }
                    }
                    sp = send.saturating_add(ssz & 1);
                }
            }
            b"ID3 " | b"id3 " => {
                let parsed = parse_id3v2_prefix_opts(chunk, out, "DFF:ID3v2", sr, false);
                if parsed > 0 {
                    out.push_raw("DFF:ID3v2", chunk);
                } else {
                    out.push_raw(format!("DFF:{id_s}"), chunk);
                }
            }
            _ => {
                out.push_raw(format!("DFF:{id_s}"), chunk);
            }
        }
        pos = end.saturating_add(sz & 1);
    }
}

// ============================================================================
// MP4 / M4A / ALAC (ISO BMFF)
// ============================================================================

fn parse_mp4_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    walk_mp4_boxes(bytes, 0, out, sr_hint, false);
}

fn mp4_next_box(data: &[u8], pos: usize) -> Option<([u8; 4], usize, usize)> {
    if pos + 8 > data.len() {
        return None;
    }
    let sz32 = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as u64;
    let btype: [u8; 4] = data[pos + 4..pos + 8].try_into().unwrap();
    let (hdr, total) = if sz32 == 1 {
        if pos + 16 > data.len() {
            return None;
        }
        let sz64 = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap());
        (16usize, sz64)
    } else if sz32 == 0 {
        (8usize, (data.len() - pos) as u64)
    } else {
        (8usize, sz32)
    };
    if total < hdr as u64 {
        return None;
    }
    let total_usize = usize::try_from(total).ok()?;
    let end = pos.checked_add(total_usize)?;
    if end > data.len() {
        return None;
    }
    Some((btype, pos + hdr, end))
}

fn walk_mp4_boxes(
    data: &[u8],
    depth: usize,
    out: &mut MetadataBundle,
    sr_hint: u32,
    inside_meta: bool,
) {
    if depth > MAX_MP4_DEPTH {
        return;
    }
    let mut pos = 0usize;
    while let Some((btype, payload_start, end)) = mp4_next_box(data, pos) {
        let payload = &data[payload_start..end];
        match &btype {
            b"moov" => walk_mp4_boxes(payload, depth + 1, out, sr_hint, false),
            b"trak" => {
                // Only inspect metadata-bearing sub-boxes inside tracks (skip media/sample tables).
                let mut sp = 0usize;
                while let Some((ct, _, cend)) = mp4_next_box(payload, sp) {
                    if matches!(&ct, b"meta" | b"udta" | b"uuid" | b"chpl") {
                        walk_mp4_boxes(&payload[sp..cend], depth + 1, out, sr_hint, false);
                    }
                    sp = cend;
                }
            }
            b"udta" => {
                // Only stash raw udta if it has non-meta child boxes, avoiding duplicating cover art.
                let mut sp = 0usize;
                let mut has_other = false;
                while let Some((ct, _, cend)) = mp4_next_box(payload, sp) {
                    if &ct != b"meta" {
                        has_other = true;
                        break;
                    }
                    sp = cend;
                }
                if has_other {
                    out.push_raw("MP4:udta", &data[pos..end]);
                }
                walk_mp4_boxes(payload, depth + 1, out, sr_hint, false);
            }
            b"meta" if !inside_meta => {
                out.push_raw("MP4:meta", &data[pos..end]);
                // ISO BMFF FullBox has 4 bytes (version + flags) before child boxes; QuickTime omits them.
                let body = if payload.len() >= 12
                    && ((mp4_next_box(payload, 0).is_none()
                        && mp4_next_box(&payload[4..], 0).is_some())
                        || (payload[0] == 0
                            && matches!(&payload[8..12], b"hdlr" | b"ilst" | b"keys" | b"free")))
                {
                    &payload[4..]
                } else {
                    payload
                };
                walk_mp4_boxes(body, depth + 1, out, sr_hint, true);
            }
            b"Xtra" => {
                out.push_raw("MP4:Xtra", &data[pos..end]);
            }
            b"uuid" => {
                out.push_raw("MP4:uuid", &data[pos..end]);
            }
            b"chpl" => {
                out.push_raw("MP4:chpl", &data[pos..end]);
                parse_mp4_chpl(payload, out, sr_hint);
            }
            b"ilst" => {
                parse_mp4_ilst(payload, out);
            }
            _ => {}
        }
        pos = end;
    }
}

fn parse_mp4_chpl(payload: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    // Nero chapters: version(1) + flags(3) + reserved(4) + count(1) + [u64 100ns][u8 len][utf8]*
    if payload.len() < 9 || !out.chapters.is_empty() {
        return;
    }
    let count = payload[8] as usize;
    let mut pos = 9usize;
    for _ in 0..count {
        if pos + 9 > payload.len() {
            break;
        }
        let ticks_100ns = u64::from_be_bytes(payload[pos..pos + 8].try_into().unwrap());
        let tlen = payload[pos + 8] as usize;
        pos += 9;
        if pos.checked_add(tlen).map_or(true, |e| e > payload.len()) {
            break;
        }
        let title = String::from_utf8_lossy(&payload[pos..pos + tlen])
            .trim_matches('\0')
            .to_string();
        let ns = ticks_100ns.saturating_mul(100);
        out.chapters.push(Chapter {
            start_frame: ns_to_frame(ns, sr_hint),
            title,
        });
        pos += tlen;
    }
}

fn mp4_atom_key(atom: &[u8; 4]) -> String {
    match atom {
        b"\xa9nam" => "title".into(),
        b"\xa9ART" => "artist".into(),
        b"\xa9alb" => "album".into(),
        b"aART" => "albumartist".into(),
        b"\xa9day" => "date".into(),
        b"\xa9gen" => "genre".into(),
        b"\xa9cmt" => "comment".into(),
        b"\xa9wrt" => "composer".into(),
        b"\xa9lyr" => "lyrics".into(),
        b"\xa9too" => "encoder".into(),
        b"\xa9grp" => "grouping".into(),
        b"desc" => "description".into(),
        b"ldes" => "longdescription".into(),
        b"cprt" => "copyright".into(),
        b"trkn" => "tracknumber".into(),
        b"disk" => "discnumber".into(),
        b"tmpo" => "bpm".into(),
        b"cpil" => "compilation".into(),
        b"pgap" => "gapless".into(),
        b"rtng" => "rating".into(),
        b"stik" => "mediakind".into(),
        b"sonm" => "titlesort".into(),
        b"soar" => "artistsort".into(),
        b"soal" => "albumsort".into(),
        b"soaa" => "albumartistsort".into(),
        b"soco" => "composersort".into(),
        b"catg" => "category".into(),
        b"keyw" => "keywords".into(),
        b"purd" => "purchasedate".into(),
        b"tvsh" => "tvshow".into(),
        b"tven" => "tvepisodeid".into(),
        b"tves" => "tvepisode".into(),
        b"tvsn" => "tvseason".into(),
        other => format!("mp4_{}", decode_latin1(other).trim().to_ascii_lowercase()),
    }
}

fn parse_mp4_ilst(ilst: &[u8], out: &mut MetadataBundle) {
    let mut pos = 0usize;
    while let Some((atom, pstart, end)) = mp4_next_box(ilst, pos) {
        let body = &ilst[pstart..end];
        if &atom == b"----" {
            let mut mean = String::new();
            let mut name = String::new();
            let mut vals: Vec<String> = Vec::new();
            let mut sp = 0usize;
            while let Some((st, sps, send)) = mp4_next_box(body, sp) {
                let sbody = &body[sps..send];
                if &st == b"mean" && sbody.len() > 4 {
                    mean = String::from_utf8_lossy(&sbody[4..])
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                } else if &st == b"name" && sbody.len() > 4 {
                    name = String::from_utf8_lossy(&sbody[4..])
                        .trim_matches('\0')
                        .trim()
                        .to_string();
                } else if &st == b"data" && sbody.len() > 8 {
                    let dtype = u32::from_be_bytes(sbody[0..4].try_into().unwrap());
                    let val = &sbody[8..];
                    if dtype == 1 || dtype == 0 {
                        vals.push(String::from_utf8_lossy(val).into_owned());
                    } else if dtype == 2 {
                        vals.push(decode_utf16(val, true));
                    } else if (dtype == 21 || dtype == 22) && !val.is_empty() {
                        if val.len() == 1 {
                            vals.push(val[0].to_string());
                        } else if val.len() == 2 {
                            vals.push(u16::from_be_bytes([val[0], val[1]]).to_string());
                        } else if val.len() == 4 {
                            vals.push(u32::from_be_bytes(val.try_into().unwrap()).to_string());
                        }
                    }
                }
                sp = send;
            }
            let key = if !name.is_empty() && !mean.is_empty() && mean != "com.apple.iTunes" {
                format!("{mean}:{name}").to_ascii_lowercase()
            } else if !name.is_empty() {
                name.to_ascii_lowercase()
            } else {
                "mp4_freeform".into()
            };
            for v in vals {
                out.set_tag(&key, &v);
            }
        } else {
            let mut sp = 0usize;
            while let Some((st, sps, send)) = mp4_next_box(body, sp) {
                let sbody = &body[sps..send];
                if &st == b"data" && sbody.len() >= 8 {
                    let dtype = u32::from_be_bytes(sbody[0..4].try_into().unwrap());
                    let val = &sbody[8..];
                    if &atom == b"covr" {
                        let hint = match dtype {
                            13 => "image/jpeg",
                            14 => "image/png",
                            27 => "image/bmp",
                            _ => "",
                        };
                        out.set_artwork(
                            Artwork {
                                mime: hint.into(),
                                bytes: val.to_vec(),
                            },
                            true,
                        );
                    } else if &atom == b"trkn" || &atom == b"disk" {
                        if val.len() >= 4 {
                            let num = u16::from_be_bytes([val[2], val[3]]);
                            let tot = if val.len() >= 6 {
                                u16::from_be_bytes([val[4], val[5]])
                            } else {
                                0
                            };
                            if num > 0 {
                                let s = if tot > 0 {
                                    format!("{num}/{tot}")
                                } else {
                                    num.to_string()
                                };
                                out.set_tag(&mp4_atom_key(&atom), &s);
                            }
                        }
                    } else if &atom == b"gnre" {
                        if val.len() >= 2 {
                            let g = u16::from_be_bytes([val[0], val[1]]);
                            if g > 0 && g <= 255 {
                                if let Some(gs) = id3v1_genre((g - 1) as u8) {
                                    out.set_tag("genre", gs);
                                }
                            }
                        }
                    } else if dtype == 1 {
                        out.set_tag(&mp4_atom_key(&atom), &String::from_utf8_lossy(val));
                    } else if dtype == 2 {
                        out.set_tag(&mp4_atom_key(&atom), &decode_utf16(val, true));
                    } else if (dtype == 21 || dtype == 22 || dtype == 0) && !val.is_empty() {
                        if val.len() == 1 {
                            out.set_tag(&mp4_atom_key(&atom), &val[0].to_string());
                        } else if val.len() == 2 {
                            let n = u16::from_be_bytes([val[0], val[1]]);
                            out.set_tag(&mp4_atom_key(&atom), &n.to_string());
                        } else if val.len() == 4 {
                            let n = u32::from_be_bytes(val.try_into().unwrap());
                            out.set_tag(&mp4_atom_key(&atom), &n.to_string());
                        }
                    }
                }
                sp = send;
            }
        }
        pos = end;
    }
}

// ============================================================================
// Ogg (Opus / Vorbis / OggFLAC)
// ============================================================================

fn read_ogg_packets(bytes: &[u8], max_packets: usize) -> Vec<Vec<u8>> {
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut cur = Vec::new();
    let mut pos = 0usize;
    let mut serial: Option<u32> = None;

    while pos + 27 <= bytes.len() && packets.len() < max_packets {
        if &bytes[pos..pos + 4] != b"OggS" {
            break;
        }
        let page_serial = u32::from_le_bytes(bytes[pos + 14..pos + 18].try_into().unwrap());
        let segs = bytes[pos + 26] as usize;
        if pos + 27 + segs > bytes.len() {
            break;
        }
        let lacing = &bytes[pos + 27..pos + 27 + segs];
        let mut data_pos = pos + 27 + segs;
        let total_laced: usize = lacing.iter().map(|&l| l as usize).sum();
        if data_pos + total_laced > bytes.len() {
            break;
        }

        if serial.is_none() {
            serial = Some(page_serial);
        }
        if serial == Some(page_serial) {
            for &l in lacing {
                let len = l as usize;
                if cur.len() + len <= MAX_OGG_HEADER_PACKET_BYTES {
                    cur.extend_from_slice(&bytes[data_pos..data_pos + len]);
                }
                data_pos += len;
                if l < 255 {
                    let pkt = std::mem::take(&mut cur);
                    let p_idx = packets.len();
                    let stop_after = if p_idx == 1 {
                        packets[0].starts_with(b"OpusHead") || packets[0].starts_with(b"\x01vorbis")
                    } else {
                        p_idx >= 1
                            && packets[0].starts_with(b"\x7fFLAC")
                            && !pkt.is_empty()
                            && (pkt[0] & 0x80) != 0
                    };
                    packets.push(pkt);
                    if stop_after || packets.len() >= max_packets {
                        return packets;
                    }
                }
            }
        } else {
            data_pos += total_laced;
        }
        pos = data_pos;
    }
    packets
}

fn parse_ogg_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    let packets = read_ogg_packets(bytes, MAX_RAW_META_BLOCKS + 2);
    if packets.is_empty() {
        return;
    }
    let p0 = &packets[0];
    if p0.starts_with(b"OpusHead") && packets.len() >= 2 {
        let p1 = &packets[1];
        if p1.starts_with(b"OpusTags") {
            out.push_raw("OGG:OpusTags", p1);
            parse_vorbis_comment_all(&p1[8..], out, 48_000);
        }
        return;
    }
    if p0.starts_with(b"\x01vorbis") && packets.len() >= 2 {
        let sr = if p0.len() >= 16 {
            u32::from_le_bytes(p0[12..16].try_into().unwrap())
        } else {
            sr_hint
        };
        let p1 = &packets[1];
        if p1.starts_with(b"\x03vorbis") {
            out.push_raw("OGG:VorbisComment", p1);
            parse_vorbis_comment_all(&p1[7..], out, sr);
        }
        return;
    }
    if p0.starts_with(b"\x7fFLAC") {
        let mut sr = sr_hint;
        if p0.len() >= 35 && &p0[9..13] == b"fLaC" {
            let sblk = &p0[17..];
            if sblk.len() >= 18 {
                sr =
                    ((sblk[10] as u32) << 12) | ((sblk[11] as u32) << 4) | ((sblk[12] as u32) >> 4);
            }
        }
        for pkt in packets.iter().skip(1) {
            if pkt.len() < 4 {
                break;
            }
            let is_last = (pkt[0] & 0x80) != 0;
            let btype = pkt[0] & 0x7F;
            let blk = &pkt[4..];
            match btype {
                4 => {
                    out.push_raw("FLAC:VORBIS_COMMENT", blk);
                    parse_vorbis_comment_all(blk, out, sr);
                }
                5 => {
                    out.push_raw("FLAC:CUESHEET", blk);
                    parse_flac_cuesheet(blk, out);
                }
                6 => {
                    out.push_raw("FLAC:PICTURE", blk);
                    if let Some((ptype, art)) = parse_flac_picture(blk) {
                        out.set_artwork(art, ptype == 3);
                    }
                }
                2 => out.push_raw("FLAC:APPLICATION", blk),
                _ => {}
            }
            if is_last {
                break;
            }
        }
    }
}

// ============================================================================
// WebM / Matroska (EBML)
// ============================================================================

fn ebml_vint(data: &[u8], pos: usize, mask_marker: bool) -> Option<(u64, usize)> {
    let first = *data.get(pos)?;
    if first == 0 {
        return None;
    }
    let width = (first.leading_zeros() as usize) + 1;
    if width > 8 || pos + width > data.len() {
        return None;
    }
    let mut val = if mask_marker {
        (first & (0xFFu8 >> width)) as u64
    } else {
        first as u64
    };
    for &b in &data[pos + 1..pos + width] {
        val = (val << 8) | b as u64;
    }
    Some((val, pos + width))
}

fn parse_mkv_metadata(bytes: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    walk_ebml(bytes, 0, out, sr_hint, 0);
}

fn walk_ebml(
    data: &[u8],
    depth: usize,
    out: &mut MetadataBundle,
    sr_hint: u32,
    timecode_scale: u64,
) {
    if depth > MAX_MKV_DEPTH {
        return;
    }
    let mut pos = 0usize;
    let mut tc_scale = if timecode_scale > 0 {
        timecode_scale
    } else {
        1_000_000
    };
    while pos < data.len() {
        let Some((id, after_id)) = ebml_vint(data, pos, false) else {
            break;
        };
        let Some((size, payload_start)) = ebml_vint(data, after_id, true) else {
            break;
        };
        let end = if size == 0x01FF_FFFF_FFFF_FFFF || size == 0xFF_FFFF_FFFF_FFFF {
            data.len()
        } else {
            match usize::try_from(size)
                .ok()
                .and_then(|s| payload_start.checked_add(s))
            {
                Some(e) if e <= data.len() => e,
                _ => break,
            }
        };
        let payload = &data[payload_start..end];
        match id {
            0x1853_8067 => walk_ebml(payload, depth + 1, out, sr_hint, tc_scale), // Segment
            0x1F43_B675 => break, // Cluster (media data)
            0x1549_A966 => {
                // Info
                out.push_raw("MKV:Info", &data[pos..end]);
                let mut ip = 0usize;
                while ip < payload.len() {
                    let Some((iid, a)) = ebml_vint(payload, ip, false) else {
                        break;
                    };
                    let Some((isz, s)) = ebml_vint(payload, a, true) else {
                        break;
                    };
                    let Some(e) = usize::try_from(isz).ok().and_then(|l| s.checked_add(l)) else {
                        break;
                    };
                    if e > payload.len() {
                        break;
                    }
                    let sub = &payload[s..e];
                    match iid {
                        0x002A_D7B1 => {
                            let mut v = 0u64;
                            for &b in sub {
                                v = (v << 8) | b as u64;
                            }
                            if v > 0 {
                                tc_scale = v;
                            }
                        }
                        0x7BA9 => out.set_tag("title", &String::from_utf8_lossy(sub)),
                        0x4D80 => out.set_tag("muxingapp", &String::from_utf8_lossy(sub)),
                        0x5741 => out.set_tag("encoder", &String::from_utf8_lossy(sub)),
                        _ => {}
                    }
                    ip = e;
                }
            }
            0x1254_C367 => {
                out.push_raw("MKV:Tags", &data[pos..end]);
                parse_mkv_tags(payload, out);
            }
            0x1941_A469 => {
                out.push_raw("MKV:Attachments", &data[pos..end]);
                parse_mkv_attachments(payload, out);
            }
            0x1043_A770 => {
                out.push_raw("MKV:Chapters", &data[pos..end]);
                parse_mkv_chapters(payload, out, sr_hint);
            }
            _ => {}
        }
        pos = end;
    }
}

fn parse_mkv_tags(tags: &[u8], out: &mut MetadataBundle) {
    let mut pos = 0usize;
    while pos < tags.len() {
        let Some((id, a)) = ebml_vint(tags, pos, false) else {
            break;
        };
        let Some((sz, s)) = ebml_vint(tags, a, true) else {
            break;
        };
        let Some(e) = usize::try_from(sz).ok().and_then(|l| s.checked_add(l)) else {
            break;
        };
        if e > tags.len() {
            break;
        }
        if id == 0x7373 || id == 0x67C8 {
            if id == 0x67C8 {
                let mut sp = s;
                let mut name = String::new();
                let mut val = String::new();
                while sp < e {
                    let Some((sid, sa)) = ebml_vint(tags, sp, false) else {
                        break;
                    };
                    let Some((ssz, ss)) = ebml_vint(tags, sa, true) else {
                        break;
                    };
                    let Some(se) = usize::try_from(ssz).ok().and_then(|l| ss.checked_add(l)) else {
                        break;
                    };
                    if se > e {
                        break;
                    }
                    if sid == 0x45A3 {
                        name = String::from_utf8_lossy(&tags[ss..se]).to_ascii_lowercase();
                    } else if sid == 0x4487 {
                        val = String::from_utf8_lossy(&tags[ss..se]).into_owned();
                    }
                    sp = se;
                }
                if !name.is_empty() && !val.is_empty() {
                    out.set_tag(&name, &val);
                }
            } else {
                parse_mkv_tags(&tags[s..e], out);
            }
        }
        pos = e;
    }
}

fn parse_mkv_attachments(att: &[u8], out: &mut MetadataBundle) {
    let mut pos = 0usize;
    while pos < att.len() {
        let Some((id, a)) = ebml_vint(att, pos, false) else {
            break;
        };
        let Some((sz, s)) = ebml_vint(att, a, true) else {
            break;
        };
        let Some(e) = usize::try_from(sz).ok().and_then(|l| s.checked_add(l)) else {
            break;
        };
        if e > att.len() {
            break;
        }
        if id == 0x61A7 {
            let mut sp = s;
            let mut fname = String::new();
            let mut mime = String::new();
            let mut fdata: Option<&[u8]> = None;
            while sp < e {
                let Some((sid, sa)) = ebml_vint(att, sp, false) else {
                    break;
                };
                let Some((ssz, ss)) = ebml_vint(att, sa, true) else {
                    break;
                };
                let Some(se) = usize::try_from(ssz).ok().and_then(|l| ss.checked_add(l)) else {
                    break;
                };
                if se > e {
                    break;
                }
                match sid {
                    0x466E => fname = String::from_utf8_lossy(&att[ss..se]).to_ascii_lowercase(),
                    0x4660 => mime = String::from_utf8_lossy(&att[ss..se]).into_owned(),
                    0x465C => fdata = Some(&att[ss..se]),
                    _ => {}
                }
                sp = se;
            }
            if let Some(img) = fdata {
                if mime.starts_with("image/")
                    || fname.ends_with(".jpg")
                    || fname.ends_with(".jpeg")
                    || fname.ends_with(".png")
                    || fname.ends_with(".webp")
                    || fname.ends_with(".gif")
                    || fname.ends_with(".bmp")
                    || fname.ends_with(".avif")
                {
                    let is_front = fname.contains("cover") || fname.contains("front");
                    out.set_artwork(
                        Artwork {
                            mime,
                            bytes: img.to_vec(),
                        },
                        is_front,
                    );
                }
            }
        }
        pos = e;
    }
}

fn parse_mkv_chapters(ch: &[u8], out: &mut MetadataBundle, sr_hint: u32) {
    if !out.chapters.is_empty() {
        return;
    }
    let mut pos = 0usize;
    while pos < ch.len() {
        let Some((id, a)) = ebml_vint(ch, pos, false) else {
            break;
        };
        let Some((sz, s)) = ebml_vint(ch, a, true) else {
            break;
        };
        let Some(e) = usize::try_from(sz).ok().and_then(|l| s.checked_add(l)) else {
            break;
        };
        if e > ch.len() {
            break;
        }
        if id == 0x45B9 {
            parse_mkv_chapters(&ch[s..e], out, sr_hint);
        } else if id == 0xB6 {
            let mut sp = s;
            let mut start_ns = 0u64;
            let mut title = String::new();
            while sp < e {
                let Some((sid, sa)) = ebml_vint(ch, sp, false) else {
                    break;
                };
                let Some((ssz, ss)) = ebml_vint(ch, sa, true) else {
                    break;
                };
                let Some(se) = usize::try_from(ssz).ok().and_then(|l| ss.checked_add(l)) else {
                    break;
                };
                if se > e {
                    break;
                }
                if sid == 0x91 {
                    let mut v = 0u64;
                    for &b in &ch[ss..se] {
                        v = (v << 8) | b as u64;
                    }
                    start_ns = v;
                } else if sid == 0x80 {
                    let mut dp = ss;
                    while dp < se {
                        let Some((did, da)) = ebml_vint(ch, dp, false) else {
                            break;
                        };
                        let Some((dsz, ds)) = ebml_vint(ch, da, true) else {
                            break;
                        };
                        let Some(de) = usize::try_from(dsz).ok().and_then(|l| ds.checked_add(l))
                        else {
                            break;
                        };
                        if de > se {
                            break;
                        }
                        if did == 0x85 {
                            title = String::from_utf8_lossy(&ch[ds..de]).into_owned();
                        }
                        dp = de;
                    }
                }
                sp = se;
            }
            if !title.is_empty() {
                out.chapters.push(Chapter {
                    start_frame: ns_to_frame(start_ns, sr_hint),
                    title,
                });
            }
        }
        pos = e;
    }
}

// ============================================================================
// WMA / ASF
// ============================================================================

const ASF_HEADER_GUID: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const ASF_CONTENT_DESC_GUID: [u8; 16] = [
    0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const ASF_EXT_CONTENT_DESC_GUID: [u8; 16] = [
    0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50,
];
const ASF_METADATA_GUID: [u8; 16] = [
    0xEA, 0xCB, 0xF8, 0xC5, 0xAF, 0x5B, 0x77, 0x48, 0x84, 0x67, 0xAA, 0x8C, 0x44, 0xFA, 0x4C, 0xCA,
];
const ASF_META_LIB_GUID: [u8; 16] = [
    0x94, 0x1C, 0x23, 0x44, 0x98, 0x94, 0xD1, 0x49, 0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x70, 0x54,
];

fn parse_asf_metadata(bytes: &[u8], out: &mut MetadataBundle) {
    if bytes.len() < 30 {
        return;
    }
    let hdr_sz_u64 = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
    let hdr_end = usize::try_from(hdr_sz_u64)
        .unwrap_or(bytes.len())
        .min(bytes.len());
    let count = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
    let mut pos = 30usize;

    for _ in 0..count.min(1024) {
        if pos + 24 > hdr_end {
            break;
        }
        let guid: [u8; 16] = bytes[pos..pos + 16].try_into().unwrap();
        let osz_u64 = u64::from_le_bytes(bytes[pos + 16..pos + 24].try_into().unwrap());
        let Ok(osz) = usize::try_from(osz_u64) else {
            break;
        };
        if osz < 24 {
            break;
        }
        let Some(end) = pos.checked_add(osz) else {
            break;
        };
        if end > hdr_end {
            break;
        }
        let body = &bytes[pos + 24..end];
        if guid == ASF_CONTENT_DESC_GUID && body.len() >= 10 {
            out.push_raw("ASF:ContentDescription", &bytes[pos..end]);
            let lens = [
                u16::from_le_bytes([body[0], body[1]]) as usize,
                u16::from_le_bytes([body[2], body[3]]) as usize,
                u16::from_le_bytes([body[4], body[5]]) as usize,
                u16::from_le_bytes([body[6], body[7]]) as usize,
                u16::from_le_bytes([body[8], body[9]]) as usize,
            ];
            let keys = ["title", "artist", "copyright", "comment", "rating"];
            let mut bp = 10usize;
            for (k, l) in keys.iter().zip(lens.iter()) {
                if bp.checked_add(*l).map_or(true, |e| e > body.len()) {
                    break;
                }
                if *l > 0 {
                    out.set_tag(k, &decode_utf16(&body[bp..bp + l], false));
                }
                bp += l;
            }
        } else if guid == ASF_EXT_CONTENT_DESC_GUID && body.len() >= 2 {
            out.push_raw("ASF:ExtendedContentDescription", &bytes[pos..end]);
            let icount = u16::from_le_bytes([body[0], body[1]]) as usize;
            let mut bp = 2usize;
            for _ in 0..icount.min(MAX_ASF_ITEMS) {
                if bp + 2 > body.len() {
                    break;
                }
                let nlen = u16::from_le_bytes([body[bp], body[bp + 1]]) as usize;
                bp += 2;
                if bp.checked_add(nlen + 4).map_or(true, |e| e > body.len()) {
                    break;
                }
                let name = decode_utf16(&body[bp..bp + nlen], false)
                    .trim_matches('\0')
                    .trim()
                    .to_ascii_lowercase();
                bp += nlen;
                let vtype = u16::from_le_bytes([body[bp], body[bp + 1]]);
                let vlen = u16::from_le_bytes([body[bp + 2], body[bp + 3]]) as usize;
                bp += 4;
                if bp.checked_add(vlen).map_or(true, |e| e > body.len()) {
                    break;
                }
                let vdata = &body[bp..bp + vlen];
                bp += vlen;
                if name == "wm/picture" && vtype == 1 && vdata.len() > 5 {
                    let ptype = vdata[0];
                    let img_len = u32::from_le_bytes(vdata[1..5].try_into().unwrap()) as usize;
                    let (mime_raw, rest) = split_id3_nul(1, &vdata[5..]);
                    let (_, img_area) = split_id3_nul(1, rest);
                    let mime = decode_utf16(mime_raw, false);
                    let take = img_len.min(img_area.len());
                    if take > 0 {
                        out.set_artwork(
                            Artwork {
                                mime,
                                bytes: img_area[..take].to_vec(),
                            },
                            ptype == 3,
                        );
                    }
                } else if vtype == 0 {
                    let key = match name.as_str() {
                        "wm/albumtitle" => "album",
                        "wm/albumartist" => "albumartist",
                        "wm/genre" => "genre",
                        "wm/year" => "date",
                        "wm/tracknumber" => "tracknumber",
                        "wm/composer" => "composer",
                        "wm/publisher" => "publisher",
                        "wm/lyrics" => "lyrics",
                        other => other,
                    };
                    out.set_tag(key, &decode_utf16(vdata, false));
                } else if vtype == 2 && vdata.len() == 4 {
                    let b = u32::from_le_bytes(vdata.try_into().unwrap()) != 0;
                    out.set_tag(&name, if b { "true" } else { "false" });
                } else if vtype == 3 && vdata.len() == 4 {
                    let n = u32::from_le_bytes(vdata.try_into().unwrap());
                    out.set_tag(&name, &n.to_string());
                } else if vtype == 4 && vdata.len() == 8 {
                    let n = u64::from_le_bytes(vdata.try_into().unwrap());
                    out.set_tag(&name, &n.to_string());
                } else if vtype == 5 && vdata.len() == 2 {
                    let n = u16::from_le_bytes([vdata[0], vdata[1]]);
                    out.set_tag(&name, &n.to_string());
                }
            }
        } else if guid == ASF_METADATA_GUID {
            out.push_raw("ASF:Metadata", &bytes[pos..end]);
        } else if guid == ASF_META_LIB_GUID {
            out.push_raw("ASF:MetadataLibrary", &bytes[pos..end]);
        }
        pos = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synchsafe(v: usize) -> [u8; 4] {
        [
            ((v >> 21) & 0x7F) as u8,
            ((v >> 14) & 0x7F) as u8,
            ((v >> 7) & 0x7F) as u8,
            (v & 0x7F) as u8,
        ]
    }

    fn build_id3v23(frames: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, payload) in frames {
            body.extend_from_slice(*id);
            body.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(payload);
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"ID3\x03\x00\x00");
        out.extend_from_slice(&synchsafe(body.len()));
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn id3v2_and_bundle_roundtrip_preserves_everything() {
        let mut txxx = vec![3u8];
        txxx.extend_from_slice(b"MY_CUSTOM_TAG\0custom value 42");
        let mut apic = vec![3u8];
        apic.extend_from_slice(b"image/png\0\x03cover\0");
        apic.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4]);
        let mut id3 = build_id3v23(&[
            (b"TIT2", b"\x03Midnight Signal"),
            (b"TPE1", b"\x03Aura Test"),
            (b"TCON", b"\x03(17)"),
            (b"TXXX", &txxx),
            (b"APIC", &apic),
        ]);
        id3.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]); // fake MP3 sync
        let mut tail = vec![0u8; 128];
        tail[0..3].copy_from_slice(b"TAG");
        tail[3..11].copy_from_slice(b"Fallback");
        tail[127] = 18;
        id3.extend_from_slice(&tail);

        let bundle = extract_metadata_from_bytes(&id3);
        assert_eq!(bundle.metadata.get("title"), Some("Midnight Signal"));
        assert_eq!(bundle.metadata.get("artist"), Some("Aura Test"));
        assert_eq!(bundle.metadata.get("genre"), Some("Rock"));
        assert_eq!(
            bundle.metadata.get("my_custom_tag"),
            Some("custom value 42")
        );
        assert_eq!(bundle.artwork.as_ref().unwrap().mime, "image/png");
        assert!(bundle.raw_metadata.iter().any(|b| b.kind == "ID3v2"));
        assert!(bundle.raw_metadata.iter().any(|b| b.kind == "ID3v1"));

        let enc = bundle.encode();
        let dec = MetadataBundle::decode(&enc).unwrap();
        assert_eq!(dec.metadata.tags, bundle.metadata.tags);
        assert_eq!(dec.artwork, bundle.artwork);
        assert_eq!(dec.raw_metadata, bundle.raw_metadata);
    }

    #[test]
    fn apev2_and_flac_vorbis_preserve_custom_keys() {
        let mut vc = Vec::new();
        let vendor = b"libFLAC 1.4.3";
        vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        vc.extend_from_slice(vendor);
        let items = [
            "TITLE=Ocean Drive",
            "ARTIST=Artist One",
            "ARTIST=Artist Two",
            "CUSTOM_MOOD=Hypnotic",
            "REPLAYGAIN_TRACK_GAIN=-7.2 dB",
        ];
        vc.extend_from_slice(&(items.len() as u32).to_le_bytes());
        for it in items {
            vc.extend_from_slice(&(it.len() as u32).to_le_bytes());
            vc.extend_from_slice(it.as_bytes());
        }
        let mut flac = Vec::from(&b"fLaC"[..]);
        let mut hdr = [0u8; 4];
        hdr[0] = 0x80 | 4;
        hdr[1] = ((vc.len() >> 16) & 0xFF) as u8;
        hdr[2] = ((vc.len() >> 8) & 0xFF) as u8;
        hdr[3] = (vc.len() & 0xFF) as u8;
        flac.extend_from_slice(&hdr);
        flac.extend_from_slice(&vc);

        let b = extract_metadata_from_bytes(&flac);
        assert_eq!(b.metadata.get("title"), Some("Ocean Drive"));
        assert_eq!(b.metadata.get("artist"), Some("Artist One / Artist Two"));
        assert_eq!(b.metadata.get("custom_mood"), Some("Hypnotic"));
        assert_eq!(b.metadata.get("replaygain_track_gain"), Some("-7.2 dB"));
        assert_eq!(b.metadata.get("vorbis_vendor"), Some("libFLAC 1.4.3"));
        assert_eq!(b.raw_metadata[0].kind, "FLAC:VORBIS_COMMENT");
        assert_eq!(b.raw_metadata[0].bytes, vc);
    }

    #[test]
    fn wav_list_info_and_bext_preserved_verbatim() {
        let mut info = Vec::from(&b"INFO"[..]);
        info.extend_from_slice(b"INAM");
        info.extend_from_slice(&5u32.to_le_bytes());
        info.extend_from_slice(b"Echo\0\0");
        info.extend_from_slice(b"ICRD");
        info.extend_from_slice(&5u32.to_le_bytes());
        info.extend_from_slice(b"2026\0\0");
        let mut ixml = b"<BWFXML><PROJECT>AuraTest</PROJECT></BWFXML>".to_vec();
        let mut wav = Vec::from(&b"RIFF\x00\x00\x00\x00WAVE"[..]);
        wav.extend_from_slice(b"LIST");
        wav.extend_from_slice(&(info.len() as u32).to_le_bytes());
        wav.extend_from_slice(&info);
        wav.extend_from_slice(b"iXML");
        wav.extend_from_slice(&(ixml.len() as u32).to_le_bytes());
        wav.append(&mut ixml);
        let riff_sz = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&riff_sz.to_le_bytes());

        let b = extract_metadata_from_bytes(&wav);
        assert_eq!(b.metadata.get("title"), Some("Echo"));
        assert_eq!(b.metadata.get("date"), Some("2026"));
        assert!(b.raw_metadata.iter().any(|r| r.kind == "WAV:LIST:INFO"));
        assert!(b.raw_metadata.iter().any(|r| r.kind == "WAV:iXML"));
    }

    #[test]
    fn mp4_ilst_and_ogg_opustags_extract_cleanly() {
        let mut data_box = Vec::from(&b"data"[..]);
        data_box.extend_from_slice(&1u32.to_be_bytes());
        data_box.extend_from_slice(&0u32.to_be_bytes());
        data_box.extend_from_slice(b"Starlight");
        let dlen = (data_box.len() + 4) as u32;
        let mut nam = Vec::new();
        nam.extend_from_slice(&(8 + dlen).to_be_bytes());
        nam.extend_from_slice(b"\xa9nam");
        nam.extend_from_slice(&dlen.to_be_bytes());
        nam.extend_from_slice(&data_box);
        let mut ilst = Vec::new();
        ilst.extend_from_slice(&((8 + nam.len()) as u32).to_be_bytes());
        ilst.extend_from_slice(b"ilst");
        ilst.extend_from_slice(&nam);
        let mut meta = Vec::new();
        meta.extend_from_slice(&((12 + ilst.len()) as u32).to_be_bytes());
        meta.extend_from_slice(b"meta");
        meta.extend_from_slice(&0u32.to_be_bytes());
        meta.extend_from_slice(&ilst);
        // Add an hdlr marker? Not needed since meta parser checks &payload[8..12] == b"ilst"!
        let mut moov = Vec::new();
        moov.extend_from_slice(&((8 + meta.len()) as u32).to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&meta);
        let mut mp4 = Vec::from(&[0, 0, 0, 16][..]);
        mp4.extend_from_slice(b"ftypM4A \x00\x00\x00\x00");
        mp4.extend_from_slice(&moov);

        let b = extract_metadata_from_bytes(&mp4);
        assert_eq!(b.metadata.get("title"), Some("Starlight"));
        assert!(b.raw_metadata.iter().any(|r| r.kind == "MP4:meta"));

        // Ogg OpusTags
        let p0 = b"OpusHead\x01\x02\x38\x01\x80\xBB\x00\x00\x00\x00\x00";
        let mut p1 = Vec::from(&b"OpusTags"[..]);
        p1.extend_from_slice(&4u32.to_le_bytes());
        p1.extend_from_slice(b"opus");
        p1.extend_from_slice(&1u32.to_le_bytes());
        let kv = b"COMPOSER=J. S. Bach";
        p1.extend_from_slice(&(kv.len() as u32).to_le_bytes());
        p1.extend_from_slice(kv);
        let mut ogg = Vec::new();
        for pkt in [&p0[..], &p1[..]] {
            ogg.extend_from_slice(b"OggS\x00\x00");
            ogg.extend_from_slice(&[0u8; 8]);
            ogg.extend_from_slice(&1u32.to_le_bytes());
            ogg.extend_from_slice(&[0u8; 8]);
            ogg.push(1);
            ogg.push(pkt.len() as u8);
            ogg.extend_from_slice(pkt);
        }
        let ob = extract_metadata_from_bytes(&ogg);
        assert_eq!(ob.metadata.get("composer"), Some("J. S. Bach"));
        assert!(ob.raw_metadata.iter().any(|r| r.kind == "OGG:OpusTags"));
    }

    #[test]
    fn untouched_lyrics_bilingual_uslt_sylt_padded_id3_and_no_fake_wav_tags() {
        // 1. Bilingual USLT + leading/trailing whitespace & newlines + multiple SYLT + slash value
        let uslt_eng = b"\x03eng\0  Line 1\nLine 2  \n";
        let uslt_jpn = b"\x03jpn\0\xE6\xAD\x8C1\n\xE6\xAD\x8C2\n";
        let comm_eng = b"\x03eng\0  keep spaces  ";
        let comm_fra = b"\x03fra\0note fr ";
        let sylt1 = b"\x03eng\x02\x01\0  Hello  \0\x00\x00\x03\xE8";
        let sylt2 = b"\x03jpn\x02\x01\0World\0\x00\x00\x07\xD0";
        let id3 = build_id3v23(&[
            (b"TIT2", b"\x03  Exact Title  "),
            (b"TPE1", b"\x03A / B\0A"),
            (b"USLT", uslt_eng),
            (b"USLT", uslt_jpn),
            (b"COMM", comm_eng),
            (b"COMM", comm_fra),
            (b"SYLT", sylt1),
            (b"SYLT", sylt2),
        ]);
        let b = extract_metadata_with_sr(&id3, 48_000);
        assert_eq!(b.metadata.get("title"), Some("  Exact Title  "));
        assert_eq!(b.metadata.get("artist"), Some("A / B / A"));
        assert_eq!(b.metadata.get("lyrics"), Some("  Line 1\nLine 2  \n"));
        assert_eq!(b.metadata.get("lyrics:jpn"), Some("歌1\n歌2\n"));
        assert_eq!(b.metadata.get("comment"), Some("  keep spaces  "));
        assert_eq!(b.metadata.get("comment:fra"), Some("note fr "));
        assert_eq!(b.lyrics.len(), 2);
        assert_eq!(b.lyrics[0].text, "  Hello  ");
        assert_eq!(b.lyrics[1].text, "World");

        // 2. WAV with WAVE_FORMAT_EXTENSIBLE + iXML + padded id3 chunk: zero fake tags, full padded id3 saved!
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&0xFFFEu16.to_le_bytes());
        fmt.extend_from_slice(&2u16.to_le_bytes());
        fmt.extend_from_slice(&48_000u32.to_le_bytes());
        fmt.extend_from_slice(&(48_000u32 * 6).to_le_bytes());
        fmt.extend_from_slice(&6u16.to_le_bytes());
        fmt.extend_from_slice(&24u16.to_le_bytes());
        fmt.extend_from_slice(&22u16.to_le_bytes());
        fmt.extend_from_slice(&24u16.to_le_bytes()); // valid_bits
        fmt.extend_from_slice(&3u32.to_le_bytes()); // channel_mask
        fmt.extend_from_slice(&[0u8; 16]);
        let mut id3_padded = id3.clone();
        id3_padded.extend_from_slice(&[0u8; 16]); // trailing padding inside id3 chunk
        let ixml = b"<BWFXML><NOTE>Raw Only</NOTE></BWFXML>";
        let mut wav = Vec::from(&b"RIFF\x00\x00\x00\x00WAVE"[..]);
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
        wav.extend_from_slice(&fmt);
        wav.extend_from_slice(b"iXML");
        wav.extend_from_slice(&(ixml.len() as u32).to_le_bytes());
        wav.extend_from_slice(ixml);
        wav.extend_from_slice(b"id3 ");
        wav.extend_from_slice(&(id3_padded.len() as u32).to_le_bytes());
        wav.extend_from_slice(&id3_padded);
        let sz = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&sz.to_le_bytes());

        let wb = extract_metadata_with_sr(&wav, 48_000);
        assert!(wb.metadata.get("wav_valid_bits").is_none());
        assert!(wb.metadata.get("wav_channel_mask").is_none());
        assert!(wb.metadata.get("wav_ixml").is_none());
        assert!(wb
            .raw_metadata
            .iter()
            .any(|r| r.kind == "WAV:iXML" && r.bytes == ixml));
        assert!(wb
            .raw_metadata
            .iter()
            .any(|r| r.kind == "WAV:ID3v2" && r.bytes == id3_padded));

        // 3. raw_truncated flag round-trips in MetadataBundle
        let tb = MetadataBundle {
            raw_truncated: true,
            ..Default::default()
        };
        let dec = MetadataBundle::decode(&tb.encode()).unwrap();
        assert!(dec.raw_truncated);
    }

    #[test]
    fn mp4_chpl_uuid_and_trak_metadata_preserved_verbatim() {
        let mut chpl_payload = vec![0u8; 8];
        chpl_payload.push(1);
        chpl_payload.extend_from_slice(&10_000_000u64.to_be_bytes()); // 1.0s
        let cname = b" Intro ";
        chpl_payload.push(cname.len() as u8);
        chpl_payload.extend_from_slice(cname);
        let mut chpl = Vec::new();
        chpl.extend_from_slice(&((8 + chpl_payload.len()) as u32).to_be_bytes());
        chpl.extend_from_slice(b"chpl");
        chpl.extend_from_slice(&chpl_payload);

        let mut uuid = Vec::new();
        let xmp = b"0123456789abcdef<xmp>ok</xmp>";
        uuid.extend_from_slice(&((8 + xmp.len()) as u32).to_be_bytes());
        uuid.extend_from_slice(b"uuid");
        uuid.extend_from_slice(xmp);

        let mut trak = Vec::new();
        trak.extend_from_slice(&((8 + chpl.len()) as u32).to_be_bytes());
        trak.extend_from_slice(b"trak");
        trak.extend_from_slice(&chpl);

        let mut moov = Vec::new();
        moov.extend_from_slice(&((8 + trak.len()) as u32).to_be_bytes());
        moov.extend_from_slice(b"moov");
        moov.extend_from_slice(&trak);

        let mut mp4 = Vec::from(&[0, 0, 0, 16][..]);
        mp4.extend_from_slice(b"ftypM4A \x00\x00\x00\x00");
        mp4.extend_from_slice(&moov);
        mp4.extend_from_slice(&uuid);

        let b = extract_metadata_with_sr(&mp4, 48_000);
        assert_eq!(b.chapters.len(), 1);
        assert_eq!(b.chapters[0].title, " Intro ");
        assert!(b
            .raw_metadata
            .iter()
            .any(|r| r.kind == "MP4:chpl" && r.bytes == chpl));
        assert!(b
            .raw_metadata
            .iter()
            .any(|r| r.kind == "MP4:uuid" && r.bytes == uuid));
    }
}
