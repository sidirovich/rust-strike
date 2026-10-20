//! Compact little-endian byte codec for UDP packets.

pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new(cap: usize) -> Writer {
        Writer { buf: Vec::with_capacity(cap) }
    }
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i16(&mut self, v: i16) {
        self.u16(v as u16);
    }
    pub fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }
    pub fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.u16(b.len() as u16);
        self.buf.extend_from_slice(b);
    }
    pub fn string(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
}

pub struct Reader<'a> {
    pub buf: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader { buf, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }
    pub fn u8(&mut self) -> Result<u8, String> {
        if self.remaining() < 1 {
            return Err("eof u8".into());
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Ok(v)
    }
    pub fn u16(&mut self) -> Result<u16, String> {
        if self.remaining() < 2 {
            return Err("eof u16".into());
        }
        let v = u16::from_le_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }
    pub fn u32(&mut self) -> Result<u32, String> {
        if self.remaining() < 4 {
            return Err("eof u32".into());
        }
        let mut b = [0u8; 4];
        b.copy_from_slice(&self.buf[self.pos..self.pos + 4]);
        self.pos += 4;
        Ok(u32::from_le_bytes(b))
    }
    pub fn u64(&mut self) -> Result<u64, String> {
        let mut b = [0u8; 8];
        if self.remaining() < 8 {
            return Err("eof u64".into());
        }
        b.copy_from_slice(&self.buf[self.pos..self.pos + 8]);
        self.pos += 8;
        Ok(u64::from_le_bytes(b))
    }
    pub fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }
    pub fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }
    pub fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let n = self.u16()? as usize;
        if self.remaining() < n {
            return Err("eof bytes".into());
        }
        let v = self.buf[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(v)
    }
    pub fn string(&mut self) -> Result<String, String> {
        String::from_utf8(self.bytes()?).map_err(|_| "utf8".into())
    }
}

// Quantization helpers.
pub fn q_pos(v: f32) -> i16 {
    ((v * 8.0).round().clamp(-32000.0, 32000.0)) as i16
}
pub fn q_pos_de(v: i16) -> f32 {
    v as f32 / 8.0
}
pub fn q_vel(v: f32) -> i16 {
    ((v * 4.0).round().clamp(-32000.0, 32000.0)) as i16
}
pub fn q_vel_de(v: i16) -> f32 {
    v as f32 / 4.0
}
pub fn q_ang(v: f32) -> i16 {
    ((v * 64.0).round().clamp(-32768.0, 32767.0)) as i16
}
pub fn q_ang_de(v: i16) -> f32 {
    v as f32 / 64.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut w = Writer::new(64);
        w.u8(7);
        w.u64(1234567890);
        w.f32(3.25);
        w.string("привет");
        w.i16(q_pos(-123.875));
        let r = &mut Reader::new(&w.buf);
        assert_eq!(r.u8().unwrap(), 7);
        assert_eq!(r.u64().unwrap(), 1234567890);
        assert_eq!(r.f32().unwrap(), 3.25);
        assert_eq!(r.string().unwrap(), "привет");
        assert_eq!(q_pos_de(r.i16().unwrap()), -123.875);
        assert_eq!(r.remaining(), 0);
    }
}
