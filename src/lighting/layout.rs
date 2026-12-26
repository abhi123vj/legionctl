//! Where each lamp sits: what the keyboard reports, and what someone has seen.
use super::protocol::Lamp;
use super::Error;
use std::fmt;

/// Where the 15IAX10 reports its 24 strips, in millimetres from the left edge.
pub const STRIP_X_MM: [f64; 24] = [
    9.0, 20.6, 31.6, 44.9, 57.1, 69.6, 85.2, 94.2, 109.2, 121.7, 134.2, 150.2, 161.2, 178.2, 194.0,
    214.9, 225.9, 240.8, 253.3, 263.4, 272.1, 294.5, 317.3, 324.4,
];
/// Width of the area the strips cover.
pub const WIDTH_MM: f64 = 333.0;

/// Left and right edge of a strip, halfway to its neighbours.
pub fn strip_edges(strip: usize) -> (f64, f64) {
    let middle = |a: usize| (STRIP_X_MM[a] + STRIP_X_MM[a + 1]) / 2.0;
    (
        if strip == 0 { 0.0 } else { middle(strip - 1) },
        if strip + 1 >= STRIP_X_MM.len() {
            WIDTH_MM
        } else {
            middle(strip)
        },
    )
}

/// The strip at a distance from the left edge, or the nearest one.
pub fn strip_at(mm: f64) -> usize {
    (0..STRIP_X_MM.len() - 1)
        .find(|s| mm < strip_edges(*s).1)
        .unwrap_or(STRIP_X_MM.len() - 1)
}

/// A position on the keyboard as seen by a person. Rows count from the back and
/// columns from the left, both starting at 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub row: u8,
    pub column: u8,
    pub label: String,
}

impl Place {
    /// Reads `ROW COLUMN [LABEL]`.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut words = text.split_whitespace();
        let mut number = |what: &str| {
            words
                .next()
                .and_then(|w| w.parse().ok())
                .filter(|n| *n > 0)
                .ok_or_else(|| Error::Invalid(format!("{what} must be a number from 1 to 255")))
        };
        Ok(Place {
            row: number("row")?,
            column: number("column")?,
            label: words.collect::<Vec<_>>().join(" "),
        })
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} {} {}", self.row, self.column, self.label)
    }
}

/// Lamp IDs index both lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// X and Y in micrometres, as reported by the keyboard.
    pub reported: Vec<[u32; 2]>,
    places: Vec<Option<Place>>,
}

impl Layout {
    pub fn new(lamps: &[Lamp]) -> Self {
        Layout {
            reported: lamps
                .iter()
                .map(|l| [l.position[0], l.position[1]])
                .collect(),
            places: vec![None; lamps.len()],
        }
    }

    /// Places lamps as one row of full-height strips in order of reported X. On a 15IAX10
    /// the strips were confirmed by eye. Leaves the places empty if the Y values differ.
    pub fn strips(lamps: &[Lamp]) -> Self {
        let mut layout = Layout::new(lamps);
        let mut order: Vec<usize> = (0..lamps.len()).collect();
        order.sort_by_key(|i| layout.reported[*i][0]);
        if layout
            .reported
            .iter()
            .all(|r| r[1] == layout.reported[0][1])
        {
            for (column, lamp) in (1..=u8::MAX).zip(order) {
                layout.places[lamp] = Some(Place {
                    row: 1,
                    column,
                    label: String::new(),
                });
            }
        }
        layout
    }

    pub fn place(&self, lamp: usize) -> Option<&Place> {
        self.places.get(lamp)?.as_ref()
    }

    /// Records a position, or clears it. Two lamps cannot share one.
    pub fn set(&mut self, lamp: usize, place: Option<Place>) -> Result<(), Error> {
        if lamp >= self.places.len() {
            return Err(Error::Invalid(format!("there is no lamp {lamp}")));
        }
        if let Some(p) = &place {
            let taken = self.places.iter().enumerate().find(|(i, other)| {
                *i != lamp
                    && other
                        .as_ref()
                        .is_some_and(|o| (o.row, o.column) == (p.row, p.column))
            });
            if let Some((other, _)) = taken {
                return Err(Error::Invalid(format!(
                    "row {} column {} is already lamp {other}",
                    p.row, p.column
                )));
            }
        }
        self.places[lamp] = place;
        Ok(())
    }

    pub fn mapped(&self) -> usize {
        self.places.iter().flatten().count()
    }

    /// Applies a mapping file: `LAMP ROW COLUMN [LABEL]` per line, `#` for comments.
    pub fn load(&mut self, text: &str) -> Result<(), Error> {
        let mut new = self.clone();
        new.places.fill(None);
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |e| Error::Invalid(format!("mapping line {}: {e}", n + 1));
            let (lamp, place) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let lamp = lamp
                .parse()
                .map_err(|_| at(Error::Invalid(format!("'{lamp}' is not a lamp number"))))?;
            if new.place(lamp).is_some() {
                return Err(at(Error::Invalid(format!("lamp {lamp} is listed twice"))));
            }
            let place = Place::parse(place).map_err(at)?;
            new.set(lamp, Some(place)).map_err(at)?;
        }
        *self = new;
        Ok(())
    }
}

/// Writes the format that `load` reads.
impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        writeln!(f, "# lamp row column label")?;
        for (i, place) in self.places.iter().enumerate() {
            if let Some(place) = place {
                writeln!(f, "{}", format!("{i} {place}").trim_end())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            reported: vec![[9_000, 99_000]; 24],
            places: vec![None; 24],
        }
    }

    #[test]
    fn mapping_round_trips() {
        let mut a = layout();
        a.set(0, Some(Place::parse("1 1 Esc to F3").unwrap()))
            .unwrap();
        a.set(23, Some(Place::parse("4 6").unwrap())).unwrap();
        let mut b = layout();
        b.load(&a.to_string()).unwrap();
        assert_eq!(a, b);
        assert_eq!(b.mapped(), 2);
        assert_eq!(b.place(0).unwrap().label, "Esc to F3");
        assert!(b.place(1).is_none() && b.place(99).is_none());
    }

    #[test]
    fn strips_tile_the_whole_width() {
        assert_eq!(strip_edges(0).0, 0.0);
        assert_eq!(strip_edges(23).1, WIDTH_MM);
        for (s, x) in STRIP_X_MM.into_iter().enumerate() {
            assert_eq!(strip_at(x), s);
            assert!(s == 23 || strip_edges(s).1 == strip_edges(s + 1).0);
        }
        assert_eq!((strip_at(-5.0), strip_at(999.0)), (0, 23));
    }

    #[test]
    fn strips_follow_reported_x() {
        let lamp = |id, x, y| Lamp {
            id,
            position: [x, y, 0],
            latency_us: 0,
            purposes: 1,
            levels: [255, 255, 255, 1],
            programmable: true,
            key: 0,
        };
        let l = Layout::strips(&[lamp(0, 30, 9), lamp(1, 10, 9), lamp(2, 20, 9)]);
        let columns: Vec<_> = (0..3).map(|i| l.place(i).unwrap().column).collect();
        assert_eq!(columns, [3, 1, 2]);
        let l = Layout::strips(&[lamp(0, 10, 9), lamp(1, 20, 5)]);
        assert_eq!(l.mapped(), 0);
        assert_eq!(Layout::strips(&[]).mapped(), 0);
    }

    #[test]
    fn rejects_bad_mappings_and_keeps_the_old_one() {
        let mut l = layout();
        l.load("# comment\n\n5 2 3 keys").unwrap();
        for bad in [
            "24 1 1",
            "x 1 1",
            "1",
            "1 1",
            "1 0 1",
            "1 1 256",
            "1 1 1\n1 2 2",
            "1 1 1\n2 1 1",
        ] {
            assert!(l.load(bad).is_err(), "{bad:?}");
        }
        assert_eq!(l.mapped(), 1);
        // Moving a lamp onto its own position is not a clash.
        l.set(5, Some(Place::parse("2 3").unwrap())).unwrap();
        l.set(5, None).unwrap();
        assert_eq!(l.mapped(), 0);
    }
}
