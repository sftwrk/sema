//! The binary snapshot frame (docs/PHYSICS.md "Frame format").
//!
//! One frame is self-describing: a fixed 64-byte header, a metadata table
//! (`name → f64`), a channel table (name, unit, dtype, shape, offset, length),
//! 8-byte-aligned channel payloads, and the events since the previous
//! snapshot. Every number is little-endian. Several frames travel together in
//! a [`bundle`] container. [`decode`] / [`decode_bundle`] are the reference
//! decoders the viewer mirrors.

use sha2::{Digest, Sha256};

/// `b"SEPF"` read as a little-endian u32.
pub const FRAME_MAGIC: u32 = u32::from_le_bytes(*b"SEPF");
/// `b"SEPM"` read as a little-endian u32.
pub const BUNDLE_MAGIC: u32 = u32::from_le_bytes(*b"SEPM");
pub const FRAME_VERSION: u16 = 1;
pub const HEADER_LEN: usize = 64;
pub const BUNDLE_HEADER_LEN: usize = 16;
pub const EVENT_LEN: usize = 40;

/// Which engine produced a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EngineKind {
    Particles = 1,
    Network = 2,
    Field = 3,
}

impl EngineKind {
    pub fn name(self) -> &'static str {
        match self {
            EngineKind::Particles => "particles",
            EngineKind::Network => "network",
            EngineKind::Field => "field",
        }
    }

    pub fn from_code(code: u8) -> Option<EngineKind> {
        match code {
            1 => Some(EngineKind::Particles),
            2 => Some(EngineKind::Network),
            3 => Some(EngineKind::Field),
            _ => None,
        }
    }
}

/// Element type of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DType {
    U8 = 1,
    U16 = 2,
    U32 = 3,
    F32 = 4,
    F64 = 5,
}

impl DType {
    pub fn size(self) -> usize {
        match self {
            DType::U8 => 1,
            DType::U16 => 2,
            DType::U32 | DType::F32 => 4,
            DType::F64 => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DType::U8 => "u8",
            DType::U16 => "u16",
            DType::U32 => "u32",
            DType::F32 => "f32",
            DType::F64 => "f64",
        }
    }

    pub fn from_code(code: u8) -> Option<DType> {
        match code {
            1 => Some(DType::U8),
            2 => Some(DType::U16),
            3 => Some(DType::U32),
            4 => Some(DType::F32),
            5 => Some(DType::F64),
            _ => None,
        }
    }
}

/// Channel payload, already in its wire type.
#[derive(Clone, Debug, PartialEq)]
pub enum ChannelData {
    U8(Vec<u8>),
    U16(Vec<u16>),
    U32(Vec<u32>),
    F32(Vec<f32>),
    F64(Vec<f64>),
}

impl ChannelData {
    pub fn dtype(&self) -> DType {
        match self {
            ChannelData::U8(_) => DType::U8,
            ChannelData::U16(_) => DType::U16,
            ChannelData::U32(_) => DType::U32,
            ChannelData::F32(_) => DType::F32,
            ChannelData::F64(_) => DType::F64,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            ChannelData::U8(v) => v.len(),
            ChannelData::U16(v) => v.len(),
            ChannelData::U32(v) => v.len(),
            ChannelData::F32(v) => v.len(),
            ChannelData::F64(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every element widened to f64 (decoder convenience).
    pub fn to_f64(&self) -> Vec<f64> {
        match self {
            ChannelData::U8(v) => v.iter().map(|x| *x as f64).collect(),
            ChannelData::U16(v) => v.iter().map(|x| *x as f64).collect(),
            ChannelData::U32(v) => v.iter().map(|x| *x as f64).collect(),
            ChannelData::F32(v) => v.iter().map(|x| *x as f64).collect(),
            ChannelData::F64(v) => v.clone(),
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            ChannelData::U8(v) => out.extend_from_slice(v),
            ChannelData::U16(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            ChannelData::U32(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            ChannelData::F32(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
            ChannelData::F64(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_le_bytes())),
        }
    }
}

/// One named array in a frame. `shape` multiplies to the element count
/// (`[N]` per-entity scalars, `[N, 3]` positions, `[nx, ny, nz]` fields).
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub unit: String,
    pub shape: Vec<u32>,
    pub data: ChannelData,
}

/// One discrete occurrence since the previous snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    /// Simulated time, seconds.
    pub t: f64,
    pub kind: u16,
    pub a: u32,
    pub b: u32,
    pub pos: [f32; 3],
    pub payload: [f32; 2],
}

/// Event kinds every engine shares; engine kinds start at 256.
pub mod event_kind {
    /// A queued command was applied: `a` = command sequence number.
    pub const COMMAND: u16 = 1;
}

/// A decoded (or to-be-encoded) frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub kind: EngineKind,
    pub frame_id: u32,
    pub step: u64,
    /// Simulated time, seconds.
    pub t: f64,
    /// Simulated seconds since the previous snapshot of this engine.
    pub dt_keyframe: f64,
    /// Entity count (cells, voxels of the export grid, particles).
    pub count: u32,
    pub meta: Vec<(String, f64)>,
    pub channels: Vec<Channel>,
    pub events: Vec<Event>,
    /// Filled by [`decode`]; recomputed by [`Frame::encode`].
    pub schema_hash: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameError(pub String);

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FrameError {}

fn err<T>(msg: impl Into<String>) -> Result<T, FrameError> {
    Err(FrameError(msg.into()))
}

fn pad8(out: &mut Vec<u8>) {
    while out.len() % 8 != 0 {
        out.push(0);
    }
}

fn put_str(out: &mut Vec<u8>, s: &str) -> Result<(), FrameError> {
    if s.len() > 255 {
        return err(format!("frame string `{s}` exceeds 255 bytes"));
    }
    out.push(s.len() as u8);
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

impl Frame {
    /// Schema hash: the first 8 bytes (LE) of SHA-256 over the engine kind,
    /// the metadata names, and each channel's name, unit, dtype and rank.
    /// Shapes are excluded so a growing population keeps its schema.
    pub fn compute_schema_hash(&self) -> u64 {
        let mut h = Sha256::new();
        h.update([self.kind as u8]);
        for (name, _) in &self.meta {
            h.update(b"m");
            h.update(name.as_bytes());
            h.update([0]);
        }
        for c in &self.channels {
            h.update(b"c");
            h.update(c.name.as_bytes());
            h.update([0]);
            h.update(c.unit.as_bytes());
            h.update([0, c.data.dtype() as u8, c.shape.len() as u8]);
        }
        let digest = h.finalize();
        u64::from_le_bytes(digest[..8].try_into().expect("8 bytes"))
    }

    /// Encode to the wire layout documented in docs/PHYSICS.md.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        if self.channels.len() > u16::MAX as usize || self.meta.len() > u16::MAX as usize {
            return err("frame has too many channels or metadata entries");
        }
        let mut out = vec![0u8; HEADER_LEN];
        for (name, value) in &self.meta {
            put_str(&mut out, name)?;
            out.extend_from_slice(&value.to_le_bytes());
        }
        // Channel table: offsets are patched once payload positions are known.
        let mut patch = Vec::with_capacity(self.channels.len());
        for c in &self.channels {
            let expected = c
                .shape
                .iter()
                .try_fold(1u64, |acc, d| acc.checked_mul(*d as u64));
            if expected != Some(c.data.len() as u64) {
                return err(format!(
                    "channel `{}` has shape {:?} but {} element(s)",
                    c.name,
                    c.shape,
                    c.data.len()
                ));
            }
            if c.shape.len() > 255 {
                return err(format!("channel `{}` has rank above 255", c.name));
            }
            put_str(&mut out, &c.name)?;
            put_str(&mut out, &c.unit)?;
            out.push(c.data.dtype() as u8);
            out.push(c.shape.len() as u8);
            for d in &c.shape {
                out.extend_from_slice(&d.to_le_bytes());
            }
            patch.push(out.len());
            out.extend_from_slice(&[0u8; 8]);
        }
        pad8(&mut out);
        for (c, at) in self.channels.iter().zip(patch) {
            let offset = out.len();
            c.data.write(&mut out);
            let len = out.len() - offset;
            out[at..at + 4].copy_from_slice(&u32_of(offset, "channel offset")?.to_le_bytes());
            out[at + 4..at + 8].copy_from_slice(&u32_of(len, "channel length")?.to_le_bytes());
            pad8(&mut out);
        }
        let events_offset = out.len();
        for e in &self.events {
            out.extend_from_slice(&e.t.to_le_bytes());
            out.extend_from_slice(&e.kind.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&e.a.to_le_bytes());
            out.extend_from_slice(&e.b.to_le_bytes());
            for p in e.pos {
                out.extend_from_slice(&p.to_le_bytes());
            }
            for p in e.payload {
                out.extend_from_slice(&p.to_le_bytes());
            }
        }
        let total = out.len();
        let h = &mut out[..HEADER_LEN];
        h[0..4].copy_from_slice(&FRAME_MAGIC.to_le_bytes());
        h[4..6].copy_from_slice(&FRAME_VERSION.to_le_bytes());
        h[6] = self.kind as u8;
        h[7] = 0;
        h[8..16].copy_from_slice(&self.compute_schema_hash().to_le_bytes());
        h[16..20].copy_from_slice(&self.frame_id.to_le_bytes());
        h[20..24].copy_from_slice(&u32_of(total, "frame length")?.to_le_bytes());
        h[24..32].copy_from_slice(&self.step.to_le_bytes());
        h[32..40].copy_from_slice(&self.t.to_le_bytes());
        h[40..48].copy_from_slice(&self.dt_keyframe.to_le_bytes());
        h[48..52].copy_from_slice(&self.count.to_le_bytes());
        h[52..54].copy_from_slice(&(self.channels.len() as u16).to_le_bytes());
        h[54..56].copy_from_slice(&(self.meta.len() as u16).to_le_bytes());
        h[56..60].copy_from_slice(&u32_of(self.events.len(), "event count")?.to_le_bytes());
        h[60..64].copy_from_slice(&u32_of(events_offset, "events offset")?.to_le_bytes());
        Ok(out)
    }

    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.name == name)
    }

    pub fn meta(&self, name: &str) -> Option<f64> {
        self.meta.iter().find(|(n, _)| n == name).map(|(_, v)| *v)
    }
}

fn u32_of(n: usize, what: &str) -> Result<u32, FrameError> {
    u32::try_from(n).map_err(|_| FrameError(format!("{what} {n} exceeds u32")))
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FrameError> {
        let end = self.pos.checked_add(n).filter(|end| *end <= self.buf.len());
        let Some(end) = end else {
            return err(format!("frame truncated at byte {}", self.pos));
        };
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    /// The next `N` bytes as an array, so fixed-width reads need no length check.
    fn array<const N: usize>(&mut self) -> Result<[u8; N], FrameError> {
        let Some((bytes, _)) = self.buf.get(self.pos..).and_then(<[u8]>::split_first_chunk) else {
            return err(format!("frame truncated at byte {}", self.pos));
        };
        self.pos += N;
        Ok(*bytes)
    }
    fn u8(&mut self) -> Result<u8, FrameError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, FrameError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, FrameError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, FrameError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Result<f32, FrameError> {
        Ok(f32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Result<f64, FrameError> {
        Ok(f64::from_le_bytes(self.array()?))
    }
    fn str(&mut self) -> Result<String, FrameError> {
        let n = self.u8()? as usize;
        String::from_utf8(self.take(n)?.to_vec())
            .map_err(|_| FrameError("frame string is not UTF-8".into()))
    }
}

/// Decode one frame; `buf` must hold exactly the frame (`total_len` bytes).
pub fn decode(buf: &[u8]) -> Result<Frame, FrameError> {
    let mut r = Reader { buf, pos: 0 };
    if r.u32()? != FRAME_MAGIC {
        return err("not a physics frame (bad magic)");
    }
    let version = r.u16()?;
    if version != FRAME_VERSION {
        return err(format!("unsupported frame version {version}"));
    }
    let kind_code = r.u8()?;
    let kind = EngineKind::from_code(kind_code)
        .ok_or_else(|| FrameError(format!("unknown engine kind {kind_code}")))?;
    let _flags = r.u8()?;
    let schema_hash = r.u64()?;
    let frame_id = r.u32()?;
    let total = r.u32()? as usize;
    if total != buf.len() {
        return err(format!(
            "frame length {total} does not match buffer length {}",
            buf.len()
        ));
    }
    let step = r.u64()?;
    let t = r.f64()?;
    let dt_keyframe = r.f64()?;
    let count = r.u32()?;
    let channel_count = r.u16()? as usize;
    let meta_count = r.u16()? as usize;
    let event_count = r.u32()? as usize;
    let events_offset = r.u32()? as usize;
    let mut meta = Vec::with_capacity(meta_count);
    for _ in 0..meta_count {
        let name = r.str()?;
        meta.push((name, r.f64()?));
    }
    let mut channels = Vec::with_capacity(channel_count);
    for _ in 0..channel_count {
        let name = r.str()?;
        let unit = r.str()?;
        let code = r.u8()?;
        let dtype = DType::from_code(code)
            .ok_or_else(|| FrameError(format!("channel `{name}`: unknown dtype {code}")))?;
        let rank = r.u8()? as usize;
        let mut shape = Vec::with_capacity(rank);
        for _ in 0..rank {
            shape.push(r.u32()?);
        }
        let offset = r.u32()? as usize;
        let len = r.u32()? as usize;
        // Checked: a crafted shape must not overflow (dev panic) or wrap
        // (release: a length check passing on an inconsistent shape).
        let bytes_needed = shape
            .iter()
            .try_fold(1u64, |acc, d| acc.checked_mul(*d as u64))
            .and_then(|elements| elements.checked_mul(dtype.size() as u64));
        if bytes_needed != Some(len as u64) {
            return err(format!(
                "channel `{name}`: {len} bytes for shape {shape:?} of {}",
                dtype.name()
            ));
        }
        let bytes = buf
            .get(offset..offset.saturating_add(len))
            .ok_or_else(|| FrameError(format!("channel `{name}` lies outside the frame")))?;
        let data = match dtype {
            DType::U8 => ChannelData::U8(bytes.to_vec()),
            DType::U16 => ChannelData::U16(
                bytes
                    .chunks_exact(2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect(),
            ),
            DType::U32 => ChannelData::U32(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| u32::from_le_bytes(*b))
                    .collect(),
            ),
            DType::F32 => ChannelData::F32(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
            ),
            DType::F64 => ChannelData::F64(
                bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| f64::from_le_bytes(*b))
                    .collect(),
            ),
        };
        channels.push(Channel {
            name,
            unit,
            shape,
            data,
        });
    }
    if event_count
        .checked_mul(EVENT_LEN)
        .and_then(|n| n.checked_add(events_offset))
        != Some(total)
    {
        return err("event table does not end the frame");
    }
    let mut r = Reader {
        buf,
        pos: events_offset,
    };
    let mut events = Vec::with_capacity(event_count);
    for _ in 0..event_count {
        let t = r.f64()?;
        let kind = r.u16()?;
        let _reserved = r.u16()?;
        let a = r.u32()?;
        let b = r.u32()?;
        let pos = [r.f32()?, r.f32()?, r.f32()?];
        let payload = [r.f32()?, r.f32()?];
        events.push(Event {
            t,
            kind,
            a,
            b,
            pos,
            payload,
        });
    }
    let frame = Frame {
        kind,
        frame_id,
        step,
        t,
        dt_keyframe,
        count,
        meta,
        channels,
        events,
        schema_hash,
    };
    if frame.compute_schema_hash() != schema_hash {
        return err("schema hash does not match the channel table");
    }
    Ok(frame)
}

/// Concatenate encoded frames into one multi-frame container: a 16-byte
/// header (`SEPM`, version u16, reserved u16, frame count u32, total length
/// u32) followed by the frames back to back. Every frame's length is a
/// multiple of 8 except possibly through its event table, so each frame is
/// padded to 8 bytes; a decoder walks frames by their `total_len` header field
/// rounded up to 8.
pub fn bundle(frames: &[&[u8]]) -> Result<Vec<u8>, FrameError> {
    let mut out = vec![0u8; BUNDLE_HEADER_LEN];
    for f in frames {
        if f.len() < HEADER_LEN
            || f.first_chunk().map(|magic| u32::from_le_bytes(*magic)) != Some(FRAME_MAGIC)
        {
            return err("bundle: every element must be an encoded physics frame");
        }
        out.extend_from_slice(f);
        pad8(&mut out);
    }
    let total = u32_of(out.len(), "bundle length")?;
    out[0..4].copy_from_slice(&BUNDLE_MAGIC.to_le_bytes());
    out[4..6].copy_from_slice(&FRAME_VERSION.to_le_bytes());
    out[8..12].copy_from_slice(&u32_of(frames.len(), "frame count")?.to_le_bytes());
    out[12..16].copy_from_slice(&total.to_le_bytes());
    Ok(out)
}

/// Split a container (or a single frame) into decoded frames.
pub fn decode_bundle(buf: &[u8]) -> Result<Vec<Frame>, FrameError> {
    if buf.first_chunk().map(|magic| u32::from_le_bytes(*magic)) == Some(FRAME_MAGIC) {
        return decode(buf).map(|f| vec![f]);
    }
    let mut r = Reader { buf, pos: 0 };
    if r.u32()? != BUNDLE_MAGIC {
        return err("not a physics frame or bundle (bad magic)");
    }
    let version = r.u16()?;
    if version != FRAME_VERSION {
        return err(format!("unsupported bundle version {version}"));
    }
    let _reserved = r.u16()?;
    let count = r.u32()? as usize;
    let total = r.u32()? as usize;
    if total != buf.len() {
        return err(format!(
            "bundle length {total} does not match buffer length {}",
            buf.len()
        ));
    }
    let mut frames = Vec::with_capacity(count);
    let mut pos = BUNDLE_HEADER_LEN;
    for _ in 0..count {
        let header = buf
            .get(pos..pos + HEADER_LEN)
            .ok_or_else(|| FrameError("bundle truncated".into()))?;
        let len = Reader {
            buf: header,
            pos: 20,
        }
        .u32()? as usize;
        let frame = buf
            .get(pos..pos + len)
            .ok_or_else(|| FrameError("bundle truncated".into()))?;
        frames.push(decode(frame)?);
        pos += len.div_ceil(8) * 8;
    }
    if pos != total {
        return err("bundle has trailing bytes");
    }
    Ok(frames)
}
