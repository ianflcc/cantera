//! A streaming NBT writer: array lengths are declared up front, so huge
//! arrays can be written piece by piece without holding them in memory.
//! The caller is trusted to write what it declared.

use fastnbt::Value;
use std::io::{self, Write};

pub(crate) const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
pub(crate) const TAG_INT: u8 = 3;
const TAG_LONG: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_DOUBLE: u8 = 6;
const TAG_BYTE_ARRAY: u8 = 7;
pub(crate) const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
pub(crate) const TAG_COMPOUND: u8 = 10;
const TAG_INT_ARRAY: u8 = 11;
const TAG_LONG_ARRAY: u8 = 12;

/// Java's "modified UTF-8": NUL as two bytes, characters outside the BMP
/// as two 3-byte surrogates.
fn java_utf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\0' => out.extend([0xC0, 0x80]),
            c if (c as u32) < 0x10000 => {
                let mut buf = [0; 4];
                out.extend(c.encode_utf8(&mut buf).as_bytes());
            }
            c => {
                let mut units = [0u16; 2];
                for &u in c.encode_utf16(&mut units).iter() {
                    out.extend([
                        0xE0 | (u >> 12) as u8,
                        0x80 | ((u >> 6) & 0x3F) as u8,
                        0x80 | (u & 0x3F) as u8,
                    ]);
                }
            }
        }
    }
    out
}

fn tag_of(v: &Value) -> u8 {
    match v {
        Value::Byte(_) => TAG_BYTE,
        Value::Short(_) => TAG_SHORT,
        Value::Int(_) => TAG_INT,
        Value::Long(_) => TAG_LONG,
        Value::Float(_) => TAG_FLOAT,
        Value::Double(_) => TAG_DOUBLE,
        Value::String(_) => TAG_STRING,
        Value::ByteArray(_) => TAG_BYTE_ARRAY,
        Value::IntArray(_) => TAG_INT_ARRAY,
        Value::LongArray(_) => TAG_LONG_ARRAY,
        Value::List(_) => TAG_LIST,
        Value::Compound(_) => TAG_COMPOUND,
    }
}

pub(crate) struct NbtWriter<W: Write> {
    w: W,
}

impl<W: Write> NbtWriter<W> {
    pub(crate) fn new(w: W) -> Self {
        NbtWriter { w }
    }

    fn raw_string(&mut self, s: &str) -> io::Result<()> {
        let bytes = java_utf8(s);
        let len = u16::try_from(bytes.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NBT string too long"))?;
        self.w.write_all(&len.to_be_bytes())?;
        self.w.write_all(&bytes)
    }

    fn header(&mut self, tag: u8, name: &str) -> io::Result<()> {
        self.w.write_all(&[tag])?;
        self.raw_string(name)
    }

    pub(crate) fn begin_root(&mut self, name: &str) -> io::Result<()> {
        self.header(TAG_COMPOUND, name)
    }

    pub(crate) fn begin_compound(&mut self, name: &str) -> io::Result<()> {
        self.header(TAG_COMPOUND, name)
    }

    /// A compound that is an element of a list (no tag, no name).
    pub(crate) fn begin_list_compound(&mut self) -> io::Result<()> {
        Ok(())
    }

    pub(crate) fn end_compound(&mut self) -> io::Result<()> {
        self.w.write_all(&[TAG_END])
    }

    pub(crate) fn byte(&mut self, name: &str, v: i8) -> io::Result<()> {
        self.header(TAG_BYTE, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    pub(crate) fn int(&mut self, name: &str, v: i32) -> io::Result<()> {
        self.header(TAG_INT, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    pub(crate) fn short(&mut self, name: &str, v: i16) -> io::Result<()> {
        self.header(TAG_SHORT, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    pub(crate) fn long(&mut self, name: &str, v: i64) -> io::Result<()> {
        self.header(TAG_LONG, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    pub(crate) fn float(&mut self, name: &str, v: f32) -> io::Result<()> {
        self.header(TAG_FLOAT, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    #[allow(dead_code)]
    pub(crate) fn double(&mut self, name: &str, v: f64) -> io::Result<()> {
        self.header(TAG_DOUBLE, name)?;
        self.w.write_all(&v.to_be_bytes())
    }

    pub(crate) fn string(&mut self, name: &str, v: &str) -> io::Result<()> {
        self.header(TAG_STRING, name)?;
        self.raw_string(v)
    }

    /// A string that is an element of a `TAG_LIST` of `TAG_STRING`.
    pub(crate) fn list_string(&mut self, v: &str) -> io::Result<()> {
        self.raw_string(v)
    }

    pub(crate) fn int_array(&mut self, name: &str, v: &[i32]) -> io::Result<()> {
        self.header(TAG_INT_ARRAY, name)?;
        self.w.write_all(&(v.len() as i32).to_be_bytes())?;
        for x in v {
            self.w.write_all(&x.to_be_bytes())?;
        }
        Ok(())
    }

    /// Starts a long array of `len` values; follow with [`Self::longs`].
    pub(crate) fn begin_long_array(&mut self, name: &str, len: u32) -> io::Result<()> {
        self.header(TAG_LONG_ARRAY, name)?;
        self.w.write_all(&(len as i32).to_be_bytes())
    }

    pub(crate) fn longs(&mut self, v: &[i64]) -> io::Result<()> {
        let mut buf = Vec::with_capacity(v.len() * 8);
        for x in v {
            buf.extend(x.to_be_bytes());
        }
        self.w.write_all(&buf)
    }

    /// Starts a byte array of `len` bytes; follow with [`Self::bytes`].
    pub(crate) fn begin_byte_array(&mut self, name: &str, len: u32) -> io::Result<()> {
        self.header(TAG_BYTE_ARRAY, name)?;
        self.w.write_all(&(len as i32).to_be_bytes())
    }

    pub(crate) fn bytes(&mut self, v: &[u8]) -> io::Result<()> {
        self.w.write_all(v)
    }

    /// Starts a list of `len` elements of type `elem_tag`.
    pub(crate) fn begin_list(&mut self, name: &str, elem_tag: u8, len: i32) -> io::Result<()> {
        self.header(TAG_LIST, name)?;
        self.w.write_all(&[elem_tag])?;
        self.w.write_all(&len.to_be_bytes())
    }

    /// A list of ints, such as `pos` or `size` of a vanilla structure.
    pub(crate) fn int_list(&mut self, name: &str, v: &[i32]) -> io::Result<()> {
        self.begin_list(name, TAG_INT, v.len() as i32)?;
        for x in v {
            self.w.write_all(&x.to_be_bytes())?;
        }
        Ok(())
    }

    /// A whole value as an element of a list of its own type.
    pub(crate) fn element(&mut self, v: &Value) -> io::Result<()> {
        self.payload(v)
    }

    /// A named value of any kind; compound keys are written sorted, so the
    /// same data always gives the same bytes.
    #[allow(dead_code)]
    pub(crate) fn value(&mut self, name: &str, v: &Value) -> io::Result<()> {
        self.header(tag_of(v), name)?;
        self.payload(v)
    }

    fn payload(&mut self, v: &Value) -> io::Result<()> {
        match v {
            Value::Byte(x) => self.w.write_all(&x.to_be_bytes()),
            Value::Short(x) => self.w.write_all(&x.to_be_bytes()),
            Value::Int(x) => self.w.write_all(&x.to_be_bytes()),
            Value::Long(x) => self.w.write_all(&x.to_be_bytes()),
            Value::Float(x) => self.w.write_all(&x.to_be_bytes()),
            Value::Double(x) => self.w.write_all(&x.to_be_bytes()),
            Value::String(s) => self.raw_string(s),
            Value::ByteArray(a) => {
                self.w.write_all(&(a.len() as i32).to_be_bytes())?;
                let bytes: Vec<u8> = a.iter().map(|b| *b as u8).collect();
                self.w.write_all(&bytes)
            }
            Value::IntArray(a) => {
                self.w.write_all(&(a.len() as i32).to_be_bytes())?;
                for x in a.iter() {
                    self.w.write_all(&x.to_be_bytes())?;
                }
                Ok(())
            }
            Value::LongArray(a) => {
                self.w.write_all(&(a.len() as i32).to_be_bytes())?;
                for x in a.iter() {
                    self.w.write_all(&x.to_be_bytes())?;
                }
                Ok(())
            }
            Value::List(items) => {
                let tag = items.first().map_or(TAG_END, tag_of);
                self.w.write_all(&[tag])?;
                self.w.write_all(&(items.len() as i32).to_be_bytes())?;
                items.iter().try_for_each(|i| self.payload(i))
            }
            Value::Compound(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                for k in keys {
                    self.value(k, &map[k])?;
                }
                self.end_compound()
            }
        }
    }

    pub(crate) fn finish(self) -> io::Result<W> {
        Ok(self.w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::{ByteArray, IntArray, LongArray};
    use serde::Serialize;

    #[derive(Serialize)]
    struct Inner {
        #[serde(rename = "Name")]
        name: String,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "PascalCase")]
    struct Root {
        version: i32,
        width: i16,
        time: i64,
        title: String,
        offset: IntArray,
        states: LongArray,
        data: ByteArray,
        entities: Vec<Inner>,
        palette: Vec<Inner>,
        meta: Inner,
    }

    #[test]
    fn nbt_matches_fastnbt() {
        let longs: Vec<i64> = (0..100).map(|i| i * 0x0123_4567_89AB - 7).collect();
        let bytes: Vec<i8> = (0..300).map(|i| (i * 37) as i8).collect();
        let root = Root {
            version: 2,
            width: -3,
            time: 1 << 40,
            title: "héllo \u{1F600} \0 end".into(),
            offset: IntArray::new(vec![0, -1, 65536]),
            states: LongArray::new(longs.clone()),
            data: ByteArray::new(bytes.clone()),
            entities: vec![],
            palette: vec![
                Inner {
                    name: "minecraft:air".into(),
                },
                Inner {
                    name: "minecraft:stone".into(),
                },
            ],
            meta: Inner { name: "x".into() },
        };
        let want =
            fastnbt::to_bytes_with_opts(&root, fastnbt::SerOpts::new().root_name("Schematic"))
                .unwrap();

        let mut w = NbtWriter::new(Vec::new());
        w.begin_root("Schematic").unwrap();
        w.int("Version", 2).unwrap();
        w.short("Width", -3).unwrap();
        w.long("Time", 1 << 40).unwrap();
        w.string("Title", "héllo \u{1F600} \0 end").unwrap();
        w.int_array("Offset", &[0, -1, 65536]).unwrap();
        w.begin_long_array("States", 100).unwrap();
        w.longs(&longs[..40]).unwrap();
        w.longs(&longs[40..]).unwrap();
        w.begin_byte_array("Data", 300).unwrap();
        let raw: Vec<u8> = bytes.iter().map(|&b| b as u8).collect();
        w.bytes(&raw[..1]).unwrap();
        w.bytes(&raw[1..]).unwrap();
        w.begin_list("Entities", TAG_END, 0).unwrap();
        w.begin_list("Palette", TAG_COMPOUND, 2).unwrap();
        for name in ["minecraft:air", "minecraft:stone"] {
            w.begin_list_compound().unwrap();
            w.string("Name", name).unwrap();
            w.end_compound().unwrap();
        }
        w.begin_compound("Meta").unwrap();
        w.string("Name", "x").unwrap();
        w.end_compound().unwrap();
        w.end_compound().unwrap();
        assert_eq!(w.finish().unwrap(), want);
    }
}
