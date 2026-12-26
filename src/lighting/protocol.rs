//! LampArray reports: finding them in the descriptor, encoding and decoding.
//! Section numbers refer to the USB HID Usage Tables 1.6.
use super::hid::{feature_fields, Field};
use super::Error;

const PAGE: u32 = 0x59 << 16;
/// LampUpdateFlags bit telling the device to show the whole batch (26.4.1).
const UPDATE_COMPLETE: u32 = 1;

/// A byte-aligned value inside a report.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    at: usize,
    len: usize,
}

impl Span {
    fn get(self, report: &[u8]) -> u32 {
        let mut raw = [0; 4];
        raw[..self.len].copy_from_slice(&report[self.at..self.at + self.len]);
        u32::from_le_bytes(raw)
    }

    fn put(self, report: &mut [u8], value: u32) {
        debug_assert!(self.len == 4 || value >> (self.len * 8) == 0);
        report[self.at..self.at + self.len].copy_from_slice(&value.to_le_bytes()[..self.len]);
    }
}

/// The fields of one report, picked out by the collection that holds them.
struct Found<'a> {
    fields: Vec<&'a Field>,
    id: u8,
    len: usize,
}

impl<'a> Found<'a> {
    fn new(all: &'a [Field], collection: u32) -> Result<Self, Error> {
        let fields: Vec<_> = all
            .iter()
            .filter(|f| f.collection == PAGE | collection)
            .collect();
        let id = fields
            .first()
            .ok_or(Error::Descriptor("a LampArray report is missing"))?
            .report;
        if id == 0 || fields.iter().any(|f| f.report != id) {
            return Err(Error::Descriptor("LampArray report IDs are inconsistent"));
        }
        let end = all
            .iter()
            .filter(|f| f.report == id)
            .map(|f| f.bit + f.bits)
            .max()
            .unwrap_or(8);
        Ok(Found {
            fields,
            id,
            len: end.div_ceil(8),
        })
    }

    fn all(&self, usage: u32) -> Result<Vec<Span>, Error> {
        self.fields
            .iter()
            .filter(|f| f.usage == PAGE | usage)
            .map(|f| match f.bits {
                8 | 16 | 32 if f.bit % 8 == 0 => Ok(Span {
                    at: f.bit / 8,
                    len: f.bits / 8,
                }),
                _ => Err(Error::Descriptor("a field is not byte-aligned")),
            })
            .collect()
    }

    fn one(&self, usage: u32) -> Result<Span, Error> {
        match self.all(usage)?[..] {
            [span] => Ok(span),
            _ => Err(Error::Descriptor("a field is missing or repeated")),
        }
    }
}

/// Device-wide attributes (26.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrayAttributes {
    pub lamp_count: u16,
    /// Width, height and depth in micrometres.
    pub bounds: [u32; 3],
    pub kind: u32,
    pub min_update_us: u32,
}

/// Attributes of one lamp (26.3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    pub id: u16,
    /// Distance from the far left corner in micrometres.
    pub position: [u32; 3],
    pub latency_us: u32,
    pub purposes: u32,
    /// Highest value allowed for red, green, blue and intensity.
    pub levels: [u8; 4],
    pub programmable: bool,
    /// Keyboard usage of the key this lamp lights, or 0 for none.
    pub key: u16,
}

/// Colour channels as sent: red, green, blue, intensity.
pub type Channels = [u8; 4];

/// Where every field lives, taken from the device's own descriptor.
#[derive(Debug, Clone, PartialEq)]
pub struct Reports {
    attributes: (u8, usize, [Span; 6]),
    request: (u8, usize, Span),
    response: (u8, usize, [Span; 12]),
    multi: (u8, usize),
    multi_count: Span,
    multi_flags: Span,
    multi_slots: Vec<(Span, [Span; 4])>,
    range: (u8, usize, [Span; 7]),
    control: (u8, usize, Span),
}

impl Reports {
    pub fn parse(descriptor: &[u8]) -> Result<Self, Error> {
        let fields = feature_fields(descriptor)?;
        let attributes = Found::new(&fields, 0x02)?;
        let request = Found::new(&fields, 0x20)?;
        let response = Found::new(&fields, 0x22)?;
        let multi = Found::new(&fields, 0x50)?;
        let range = Found::new(&fields, 0x60)?;
        let control = Found::new(&fields, 0x70)?;

        let ids = multi.all(0x21)?;
        let channels = [
            multi.all(0x51)?,
            multi.all(0x52)?,
            multi.all(0x53)?,
            multi.all(0x54)?,
        ];
        if ids.is_empty() || channels.iter().any(|c| c.len() != ids.len()) {
            return Err(Error::Descriptor("update slots do not match"));
        }
        let multi_slots = ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, [0, 1, 2, 3].map(|c: usize| channels[c][i])))
            .collect();

        Ok(Reports {
            attributes: (
                attributes.id,
                attributes.len,
                spans(&attributes, [0x03, 0x04, 0x05, 0x06, 0x07, 0x08])?,
            ),
            request: (request.id, request.len, request.one(0x21)?),
            response: (
                response.id,
                response.len,
                spans(
                    &response,
                    [
                        0x21, 0x23, 0x24, 0x25, 0x27, 0x26, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D,
                    ],
                )?,
            ),
            multi: (multi.id, multi.len),
            multi_count: multi.one(0x03)?,
            multi_flags: multi.one(0x55)?,
            multi_slots,
            range: (
                range.id,
                range.len,
                spans(&range, [0x55, 0x61, 0x62, 0x51, 0x52, 0x53, 0x54])?,
            ),
            control: (control.id, control.len, control.one(0x71)?),
        })
    }

    /// How many lamps fit in one update report.
    pub fn slots(&self) -> usize {
        self.multi_slots.len()
    }

    /// Size of a buffer that can hold any of these reports.
    pub fn max_len(&self) -> usize {
        [
            self.attributes.1,
            self.request.1,
            self.response.1,
            self.multi.1,
            self.range.1,
            self.control.1,
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
    }

    /// Report name, ID and length including the ID byte, for display.
    pub fn summary(&self) -> [(&'static str, u8, usize); 6] {
        [
            ("array attributes", self.attributes.0, self.attributes.1),
            ("lamp request", self.request.0, self.request.1),
            ("lamp response", self.response.0, self.response.1),
            ("multi update", self.multi.0, self.multi.1),
            ("range update", self.range.0, self.range.1),
            ("control", self.control.0, self.control.1),
        ]
    }

    pub fn attributes_request(&self) -> Vec<u8> {
        blank(self.attributes.0, self.attributes.1)
    }

    pub fn decode_attributes(&self, report: &[u8]) -> Result<ArrayAttributes, Error> {
        let (id, len, f) = &self.attributes;
        check(report, *id, *len)?;
        let [count, width, height, depth, kind, interval] = f.map(|s| s.get(report));
        Ok(ArrayAttributes {
            lamp_count: count as u16,
            bounds: [width, height, depth],
            kind,
            min_update_us: interval,
        })
    }

    pub fn encode_lamp_request(&self, lamp: u16) -> Vec<u8> {
        let mut report = blank(self.request.0, self.request.1);
        self.request.2.put(&mut report, lamp.into());
        report
    }

    pub fn lamp_response(&self) -> Vec<u8> {
        blank(self.response.0, self.response.1)
    }

    pub fn decode_lamp(&self, report: &[u8]) -> Result<Lamp, Error> {
        let (id, len, f) = &self.response;
        check(report, *id, *len)?;
        let v = f.map(|s| s.get(report));
        let level = |n: u32| n.min(255) as u8;
        Ok(Lamp {
            id: v[0] as u16,
            position: [v[1], v[2], v[3]],
            latency_us: v[4],
            purposes: v[5],
            levels: [level(v[6]), level(v[7]), level(v[8]), level(v[9])],
            programmable: v[10] != 0,
            key: v[11] as u16,
        })
    }

    /// Encodes up to `slots()` lamp colours into `out` and returns the report.
    /// `last` marks the end of a batch, which the device then shows at once.
    pub fn encode_multi<'a>(
        &self,
        out: &'a mut [u8],
        lamps: impl ExactSizeIterator<Item = (u16, Channels)>,
        last: bool,
    ) -> Result<&'a [u8], Error> {
        let count = lamps.len();
        if count == 0 || count > self.slots() {
            return Err(Error::Invalid(format!(
                "cannot update {count} lamps at once"
            )));
        }
        let report = start(out, self.multi.0, self.multi.1)?;
        self.multi_count.put(report, count as u32);
        self.multi_flags
            .put(report, if last { UPDATE_COMPLETE } else { 0 });
        for ((id, channels), (lamp, color)) in self.multi_slots.iter().zip(lamps) {
            id.put(report, lamp.into());
            for (span, value) in channels.iter().zip(color) {
                span.put(report, value.into());
            }
        }
        Ok(report)
    }

    /// Sets lamps `first` to `last`, both included, to one colour.
    pub fn encode_range<'a>(
        &self,
        out: &'a mut [u8],
        first: u16,
        last: u16,
        color: Channels,
    ) -> Result<&'a [u8], Error> {
        if first > last {
            return Err(Error::Invalid(format!("lamp range {first} to {last}")));
        }
        let (id, len, f) = &self.range;
        let report = start(out, *id, *len)?;
        let [r, g, b, i] = color.map(u32::from);
        let values = [UPDATE_COMPLETE, first.into(), last.into(), r, g, b, i];
        for (span, value) in f.iter().zip(values) {
            span.put(report, value);
        }
        Ok(report)
    }

    /// `autonomous` true hands the lamps to the firmware, false to this program (26.10.1).
    pub fn encode_control<'a>(
        &self,
        out: &'a mut [u8],
        autonomous: bool,
    ) -> Result<&'a [u8], Error> {
        let report = start(out, self.control.0, self.control.1)?;
        self.control.2.put(report, autonomous.into());
        Ok(report)
    }
}

fn spans<const N: usize>(found: &Found, usages: [u32; N]) -> Result<[Span; N], Error> {
    let mut out = [Span { at: 0, len: 0 }; N];
    for (span, usage) in out.iter_mut().zip(usages) {
        *span = found.one(usage)?;
    }
    Ok(out)
}

fn blank(id: u8, len: usize) -> Vec<u8> {
    let mut report = vec![0; len];
    report[0] = id;
    report
}

fn start(out: &mut [u8], id: u8, len: usize) -> Result<&mut [u8], Error> {
    let report = out
        .get_mut(..len)
        .ok_or_else(|| Error::Invalid("report buffer is too small".into()))?;
    report.fill(0);
    report[0] = id;
    Ok(report)
}

fn check(report: &[u8], id: u8, len: usize) -> Result<(), Error> {
    if report.len() != len {
        return Err(Error::Length {
            report: id,
            expected: len,
            actual: report.len(),
        });
    }
    if report[0] != id {
        return Err(Error::Reply(format!("report {} for {id}", report[0])));
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Array attributes reply from the same keyboard.
    pub const ATTRIBUTES: &str = "011800c8140500d8d00100b80b00000100000060090000";

    pub fn hex(s: &str) -> Vec<u8> {
        let digits: Vec<_> = s.chars().filter_map(|c| c.to_digit(16)).collect();
        digits.chunks(2).map(|d| (d[0] * 16 + d[1]) as u8).collect()
    }

    /// Report descriptor of interface 1, read from a real 15IAX10 (BIOS S2CN26WW).
    pub fn descriptor() -> Vec<u8> {
        include_bytes!("../../tests/lamparray_descriptor.bin").to_vec()
    }

    fn reports() -> Reports {
        Reports::parse(&descriptor()).unwrap()
    }

    #[test]
    fn finds_every_report_in_the_captured_descriptor() {
        let r = reports();
        assert_eq!(r.slots(), 8);
        assert_eq!(r.max_len(), 51);
        let ids = r.summary().map(|(_, id, len)| (id, len));
        assert_eq!(ids, [(1, 23), (2, 3), (3, 29), (4, 51), (5, 10), (6, 2)]);
    }

    #[test]
    fn rejects_descriptors_without_a_full_lamparray() {
        // Dropping the last collection removes the control report.
        let mut d = descriptor();
        let control = d.windows(2).position(|w| w == [0x85, 0x06]).unwrap();
        d.truncate(control);
        d.push(0xC0);
        assert!(matches!(Reports::parse(&d), Err(Error::Descriptor(_))));
        assert!(Reports::parse(&[0x05, 0x01]).is_err());
    }

    #[test]
    fn decodes_captured_attributes() {
        let a = reports().decode_attributes(&hex(ATTRIBUTES)).unwrap();
        assert_eq!(
            a,
            ArrayAttributes {
                lamp_count: 24,
                bounds: [333_000, 119_000, 3_000],
                kind: 1,
                min_update_us: 2_400,
            }
        );
    }

    #[test]
    fn rejects_replies_with_the_wrong_id_or_length() {
        let r = reports();
        let mut a = hex(ATTRIBUTES);
        assert!(matches!(
            r.decode_attributes(&a[..22]),
            Err(Error::Length {
                expected: 23,
                actual: 22,
                ..
            })
        ));
        assert!(r.decode_attributes(&[]).is_err());
        a[0] = 3;
        assert!(matches!(r.decode_attributes(&a), Err(Error::Reply(_))));
        assert!(r.decode_lamp(&[3; 28]).is_err());
    }

    #[test]
    fn encodes_updates_byte_for_byte() {
        let r = reports();
        let mut buf = [0xAA; 51];
        let lamps = [(0, [1, 2, 3, 1]), (0x0117, [255, 0, 9, 1])];
        let report = r.encode_multi(&mut buf, lamps.into_iter(), true).unwrap();
        let mut want = vec![4, 2, 1, 0, 0, 0x17, 0x01];
        want.resize(19, 0); // unused lamp IDs are zero, not left over
        want.extend([1, 2, 3, 1, 255, 0, 9, 1]);
        want.resize(51, 0);
        assert_eq!(report, want);

        let report = r.encode_range(&mut buf, 0, 23, [9, 8, 7, 1]).unwrap();
        assert_eq!(report, [5, 1, 0, 0, 23, 0, 9, 8, 7, 1]);
        assert_eq!(r.encode_control(&mut buf, false).unwrap(), [6, 0]);
        assert_eq!(r.encode_control(&mut buf, true).unwrap(), [6, 1]);
        assert_eq!(r.encode_lamp_request(23), [2, 23, 0]);
    }

    #[test]
    fn enforces_slot_and_range_limits() {
        let r = reports();
        let mut buf = [0; 51];
        let lamps = |n| (0..n).map(|i| (i, [0; 4])).collect::<Vec<_>>().into_iter();
        assert!(r.encode_multi(&mut buf, lamps(0), true).is_err());
        assert!(r.encode_multi(&mut buf, lamps(9), true).is_err());
        let full = r.encode_multi(&mut buf, lamps(8), false).unwrap();
        assert_eq!(full[..3], [4, 8, 0]);
        assert!(r.encode_range(&mut buf, 2, 1, [0; 4]).is_err());
        assert!(r.encode_control(&mut buf[..1], true).is_err());
    }
}
